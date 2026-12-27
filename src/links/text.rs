//! What the text of a link says, which its maker signs.

use std::collections::BTreeSet;

use jiff::Timestamp;
use serde::Deserialize;

use crate::encryption::Uuid;
use crate::lists::text::read_time;
use crate::owner::read_box_key;

/// How many collections one link can show.
const MOST_COLLECTIONS: usize = 100;

/// What somebody with the link can do.
#[ derive( Clone , Copy , Debug , PartialEq , Eq , Deserialize ) ]
#[ serde( rename_all = "lowercase" ) ]
pub enum Kind {
	/// Look at the docs of one list.
	View ,
	/// Put something into a drop box, and nothing else.
	Send ,
}

impl Kind {
	#[ must_use ]
	pub const fn as_str( self ) -> &'static str {
		match self {
			Self::View => "view" ,
			Self::Send => "send" ,
		}
	}
}

/// What is kept, sent and signed is always its exact text.
#[ derive( Clone , Debug , PartialEq , Eq , Deserialize ) ]
#[ serde( deny_unknown_fields ) ]
pub struct Text {
	pub id: Uuid ,
	pub kind: Kind ,
	pub app: Uuid ,
	/// When it ends.
	#[ serde( default , deserialize_with = "read_time" ) ]
	pub ends: Option<Timestamp> ,
	/// The list whose docs a view link shows.
	#[ serde( default ) ]
	pub list: Option<Uuid> ,
	/// In which collections, in the order of their UUIDs.
	#[ serde( default ) ]
	pub collections: Vec<Uuid> ,
	/// Whether the page can call lambdas.
	#[ serde( default ) ]
	pub lambdas: bool ,
	/// The public half of the key in the link, in Base64url.
	#[ serde( default ) ]
	pub key: Option<String> ,
	/// The drop box of a send link.
	#[ serde( default , rename = "box" ) ]
	pub drop: Option<Uuid> ,
}

impl Text {
	/// # Errors
	///
	/// With what is wrong, for a person.
	pub fn read( text: &str ) -> Result<Self , &'static str> {
		let link: Self = serde_json::from_str( text ).map_err( |_| "This is no link." )?;
		let is_view = link.kind == Kind::View;
		if link.list.is_some() != is_view
			|| link.key.is_some() != is_view
			|| link.drop.is_some() == is_view
			|| link.collections.is_empty() == is_view
			|| link.lambdas && !is_view
		{
			return Err( "The link does not say what it is for." );
		}
		if link.key.as_ref().is_some_and( |key| read_box_key( key ).is_none() ) {
			return Err( "The key of the link is not good." );
		}
		let sorted: BTreeSet<_> = link.collections.iter().copied().collect();
		if link.collections.len() > MOST_COLLECTIONS
			|| !sorted.into_iter().eq( link.collections.clone() )
		{
			return Err( "The collections of the link are not in their order." );
		}
		Ok( link )
	}

	#[ must_use ]
	pub fn is_over( &self , now: Timestamp ) -> bool {
		self.ends.is_some_and( |ends| ends <= now )
	}
}

#[ cfg( test ) ]
mod tests {
	use base64::Engine as _;
	use base64::engine::general_purpose::URL_SAFE_NO_PAD;
	use serde_json::{ Value , json };

	use super::*;
	use crate::encryption::{ BoxKey , Key };

	#[ test ]
	fn only_what_says_all_of_itself_is_a_link() {
		let key = BoxKey::saved( &Key::random() ).public();
		let key = URL_SAFE_NO_PAD.encode( key.as_bytes() );
		let id = |digit: u8| Uuid( [ digit; 16 ] ).to_string();
		let view = json!( {
			"id": id( 1 ) , "kind": "view" , "app": id( 2 ) , "list": id( 3 ) ,
			"collections": [ id( 4 ) , id( 5 ) ] , "key": key , "ends": "2027-01-31T23:00:00Z" ,
		} );
		let send = json!( { "id": id( 1 ) , "kind": "send" , "app": id( 2 ) , "box": id( 6 ) } );
		let with = |link: &Value , name: &str , value: Value| {
			let mut link = link.clone();
			link[ name ] = value;
			Text::read( &link.to_string() )
		};
		let read = Text::read( &view.to_string() ).unwrap();
		let end = read.ends.unwrap();
		assert!( read.is_over( end ) && !read.is_over( end - jiff::SignedDuration::from_secs( 1 ) ) );
		assert!( Text::read( &send.to_string() ).is_ok() );
		assert!( with( &view , "lambdas" , true.into() ).unwrap().lambdas );
		for ( link , name , value ) in [
			( &view , "collections" , json!( [] ) ) ,
			( &view , "collections" , json!( [ id( 5 ) , id( 4 ) ] ) ) ,
			( &view , "collections" , json!( [ id( 4 ) , id( 4 ) ] ) ) ,
			( &view , "list" , Value::Null ) ,
			( &view , "key" , Value::Null ) ,
			( &view , "key" , "AAAA".into() ) ,
			( &view , "box" , id( 6 ).into() ) ,
			( &view , "kind" , "send".into() ) ,
			( &view , "kind" , "all".into() ) ,
			( &view , "ends" , "2027-01-31".into() ) ,
			( &view , "more" , true.into() ) ,
			( &send , "box" , Value::Null ) ,
			( &send , "lambdas" , true.into() ) ,
			( &send , "collections" , json!( [ id( 4 ) ] ) ) ,
			( &send , "list" , id( 3 ).into() ) ,
		] {
			assert!( with( link , name , value.clone() ).is_err() , "took {name}: {value}" );
		}
	}
}
