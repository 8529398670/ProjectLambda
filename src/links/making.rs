//! Making links, showing them to those who can see what they show, and stopping them.

use anyhow::Result;
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use jiff::Timestamp;

use super::store::{ Drop , Saved , SealedRange , covered , ranges_of , stop };
use super::text::{ Kind , Text };
use super::{ Links , change , no_link , read_uuid };
use crate::docs::{ self , read_bytes };
use crate::encryption::{ BOX_GROWS , KEY_SIZE , SecretHash , Statement , Uuid };
use crate::json::Json;
use crate::keeping::trusted_now;
use crate::lists::{ self , Sight };
use crate::people::Instance;
use crate::store::{ BOXES , OPEN_LINK_KEYS , OPEN_LINKS , Tx , WriteTx };
use crate::wire::{ Call , Failure , Input , Reach };

/// How many links one account can have in an instance.
const MOST_LINKS: usize = 500;

/// How many secrets of a list can be sealed at once.
const MOST_SECRETS: u64 = 10_000;

/// Some secrets of a list, sealed for a link, as a browser sends them.
struct NewKeys {
	from: u64 ,
	range: SealedRange ,
}

impl NewKeys {
	/// The host cannot open them, but it knows how long they have to be.
	fn read( input: &Input , text: &Text ) -> Result<Self , Failure> {
		let wrong = || Failure::bad_input( "key" , "These are not the secrets of the list." );
		let number = |name| input.optional_number( name )?.ok_or_else( wrong );
		let ( from , to ) = ( number( "from" )? , number( "to" )? );
		let count = ( to + 1 ).checked_sub( from ).filter( |count| ( 1..=MOST_SECRETS ).contains( count ) );
		let count = usize::try_from( count.ok_or_else( wrong )? ).map_err( |_| wrong() )?;
		let sealed = read_bytes( input , "key" )?;
		if sealed.len() != BOX_GROWS + count * text.collections.len() * KEY_SIZE {
			return Err( wrong() );
		}
		Ok( Self { from , range: SealedRange { to , key: URL_SAFE_NO_PAD.encode( sealed ) } } )
	}

	/// Saves them, if they are the next ones that the link needs.
	fn save( &self , tx: &WriteTx , link: Uuid , newest: u64 ) -> Result<()> {
		if self.from != covered( tx , link )? + 1 || self.range.to > newest {
			return Err( Failure::sharing_changed().into() );
		}
		let place = [ link.as_bytes() , &self.from.to_be_bytes()[ .. ] ].concat();
		tx.put( OPEN_LINK_KEYS , &place , &self.range )
	}
}

/// The number of the newest secret of a list that an account manages.
fn newest_secret( tx: &Tx , account: Uuid , list: Uuid ) -> Result<u64> {
	let rights = Sight::new( tx , account ).in_list( list )?;
	if !rights.is_some_and( |own| own.manages ) {
		return Err( Failure::not_allowed( "Only who manages the list can do that." ).into() );
	}
	let found = lists::find( tx , list )?.ok_or_else( no_link )?;
	Ok( found.1.secret.number )
}

impl Links {
	/// Saves a link that a browser made and signed.
	pub( super ) fn make( &self , call: &Call , input: &Input ) -> Result<Json> {
		let reach = call.reach()?;
		let instance = self.instance( reach )?;
		let signed = input.text( "text" )?;
		let text = Text::read( signed ).map_err( |problem| Failure::bad_input( "text" , problem ) )?;
		let signature = read_bytes( input , "signature" )?;
		let keys = self.people.account_keys( reach.account )?.ok_or_else( Failure::bad_signature )?;
		if input.optional_number( "key_number" )? != Some( keys.number ) {
			return Err( Failure::other_account_key( keys.number ).into() );
		}
		keys.sign
			.check( &Statement::link_text( signed ) , &signature )
			.map_err( |_| Failure::bad_signature() )?;
		let hash = <[ u8; KEY_SIZE ]>::try_from( read_bytes( input , "secret" )? );
		let hash = hash.map_err( |_| Failure::bad_input( "secret" , "This is not a hash." ) )?;
		let now = trusted_now();
		if text.is_over( now ) {
			return Err( Failure::bad_input( "ends" , "That time is over already." ).into() );
		}
		// It counts as an account, so it must not be the one of anybody.
		if text.app != reach.app || self.people.is_account( text.id )? {
			return Err( Failure::bad_input( "text" , "The link is not for this app." ).into() );
		}
		for id in &text.collections {
			let known = instance.collections.all().into_iter().find( |one| one.id == *id );
			let is_here = known.is_some_and( |one| reach.reads( &one.name ) );
			if !is_here {
				let problem = "The page does not list one of these collections.";
				return Err( Failure::bad_input( "text" , problem ).into() );
			}
		}
		let new = match text.kind {
			Kind::View => Some( NewKeys::read( input , &text )? ) ,
			Kind::Send => None ,
		};
		let saved = Saved {
			text: signed.to_owned() ,
			signature: URL_SAFE_NO_PAD.encode( signature ) ,
			by: reach.account ,
			key_number: keys.number ,
			secret: SecretHash::saved( hash ) ,
			made: now ,
		};
		let size = saved.text.len() + new.as_ref().map_or( 0 , |new| new.range.key.len() );
		self.check_space( size )?;
		change( reach , &instance , |tx| {
			let all = tx.all::<Saved>( OPEN_LINKS )?;
			if all.iter().any( |( place , _ )| *place == text.id.as_bytes() ) {
				return Err( Failure::bad_input( "text" , "There is such a link already." ).into() );
			}
			if all.iter().filter( |( _ , one )| one.by == reach.account ).count() >= MOST_LINKS {
				let problem = format!( "One account can have {MOST_LINKS} links." );
				return Err( Failure::bad_input( "text" , &problem ).into() );
			}
			self.people.take_storage( tx , reach.account , size as u64 )?;
			if let ( Some( list ) , Some( new ) ) = ( text.list , &new ) {
				let newest = newest_secret( tx , reach.account , list )?;
				if new.range.to != newest {
					return Err( Failure::sharing_changed().into() );
				}
				new.save( tx , text.id , newest )?;
			}
			if let Some( id ) = text.drop {
				let found =
					tx.get::<Drop>( BOXES , id.as_bytes() )?.filter( |one| one.is_open( now ) );
				let found = found.ok_or_else( super::boxes::no_box )?;
				let place = ( found.collection , found.doc );
				if !docs::is_shared_by( tx , &instance , place , reach.account )? {
					return Err( super::boxes::no_box().into() );
				}
			}
			tx.put( OPEN_LINKS , text.id.as_bytes() , &saved )
		})?;
		Ok( Json::object( [ ( "id" , text.id.into() ) ] ) )
	}

	/// Gives the links of this app that show a list which the account gets to, or that lead to a box
	/// of a doc which it can read. So everybody knows who else can see what they write.
	/// The host's own screens get all that the account made.
	pub( super ) fn list( &self , call: &Call , input: &Input ) -> Result<Json> {
		let reach = call.reach()?;
		let instance = self.instance( reach )?;
		let only = |name| input.value( name ).is_some().then( || read_uuid( input , name ) ).transpose();
		let ( list , drop ) = ( only( "list" )? , only( "box" )? );
		let mut items = Vec::new();
		let found = instance.database.view( |tx| tx.all::<Saved>( OPEN_LINKS ) )?;
		for ( place , saved ) in found {
			let ( id , text ) = ( Uuid::from_slice( &place )? , saved.read()? );
			let is_wanted = list.is_none_or( |one| text.list == Some( one ) )
				&& drop.is_none_or( |one| text.drop == Some( one ) );
			let is_own_screen = saved.by == reach.account && reach.app == reach.account;
			if !is_wanted || text.app != reach.app && !is_own_screen {
				continue;
			}
			let is_near = is_own_screen
				|| instance.database.view( |tx| is_near( tx , &instance , reach , &text ) )?;
			if is_near {
				let works = self.people.live_link( &instance , id )?.is_some();
				items.push( show( id , &saved , &text , works ) );
			}
		}
		Ok( Json::object( [ ( "items" , Json::List( items ) ) ] ) )
	}

	/// Stops a link. Whoever manages what it shows can do that, and whoever made it, also from the
	/// host's own screens.
	pub( super ) fn stop( &self , call: &Call , input: &Input ) -> Result<Json> {
		let ( reach , id ) = ( call.reach()? , read_uuid( input , "id" )? );
		let instance = self.instance( reach )?;
		change( reach , &instance , |tx| {
			let saved = tx.get::<Saved>( OPEN_LINKS , id.as_bytes() )?.ok_or_else( no_link )?;
			let text = saved.read()?;
			let is_own = saved.by == reach.account;
			let is_here = text.app == reach.app || is_own && reach.app == reach.account;
			if !is_here || !is_own && !is_near( tx , &instance , reach , &text )? {
				return Err( no_link().into() );
			}
			let may = is_own
				|| match ( text.list , text.drop ) {
					( Some( list ) , _ ) => newest_secret( tx , reach.account , list ).is_ok() ,
					( _ , Some( drop ) ) => match tx.get::<Drop>( BOXES , drop.as_bytes() )? {
						Some( one ) => {
							let place = ( one.collection , one.doc );
							docs::is_shared_by( tx , &instance , place , reach.account )?
						}
						None => true ,
					} ,
					_ => false ,
				};
			if !may {
				let message = "Only who made the link or manages what it shows can stop it.";
				return Err( Failure::not_allowed( message ).into() );
			}
			stop( tx , id , &text , trusted_now() )?;
			Ok( Json::object( [ ( "list" , text.list.into() ) ] ) )
		})
	}

	/// Saves the newer secrets of a list for one of its links.
	pub( super ) fn add_keys( &self , call: &Call , input: &Input ) -> Result<Json> {
		let ( reach , id ) = ( call.reach()? , read_uuid( input , "id" )? );
		let instance = self.instance( reach )?;
		change( reach , &instance , |tx| {
			let saved = tx.get::<Saved>( OPEN_LINKS , id.as_bytes() )?.ok_or_else( no_link )?;
			let text = saved.read()?;
			let newest = newest_secret( tx , reach.account , text.list.ok_or_else( no_link )? )?;
			let new = NewKeys::read( input , &text )?;
			self.check_space( new.range.key.len() )?;
			new.save( tx , id , newest )?;
			Ok( Json::object( [] ) )
		})
	}
}

/// Whether an account can see what a link is for.
fn is_near( tx: &Tx , instance: &Instance , reach: &Reach , text: &Text ) -> Result<bool> {
	if let Some( list ) = text.list {
		return Ok( Sight::new( tx , reach.account ).in_list( list )?.is_some() );
	}
	let Some( drop ) = text.drop else { return Ok( false ) };
	let Some( drop ) = tx.get::<Drop>( BOXES , drop.as_bytes() )? else { return Ok( false ) };
	docs::is_read_by( tx , instance , ( drop.collection , drop.doc ) , reach.account )
}

fn show( id: Uuid , saved: &Saved , text: &Text , works: bool ) -> Json {
	Json::object( [
		( "id" , id.into() ) ,
		( "kind" , text.kind.as_str().into() ) ,
		( "text" , saved.text.as_str().into() ) ,
		( "signature" , saved.signature.as_str().into() ) ,
		( "by" , saved.by.into() ) ,
		( "key_number" , saved.key_number.into() ) ,
		( "made" , saved.made.into() ) ,
		( "works" , works.into() ) ,
	])
}

/// The links of a list that do not have its newest secret yet, for the browser of an account that
/// manages it.
pub( crate ) fn waiting( tx: &Tx , account: Uuid , now: Timestamp ) -> Result<Vec<Json>> {
	let mut found = Vec::new();
	for ( place , saved ) in tx.all::<Saved>( OPEN_LINKS )? {
		let ( id , text ) = ( Uuid::from_slice( &place )? , saved.read()? );
		let Some( list ) = text.list.filter( |_| !text.is_over( now ) ) else { continue };
		let Ok( newest ) = newest_secret( tx , account , list ) else { continue };
		let last = covered( tx , id )?;
		if last < newest {
			let Json::Object( mut shown ) = show( id , &saved , &text , true ) else { continue };
			shown.insert( "from".to_owned() , ( last + 1 ).into() );
			found.push( Json::Object( shown ) );
		}
	}
	Ok( found )
}

/// The secrets of a list that a link has, for the shell of a visitor.
pub( crate ) fn keys_for( tx: &Tx , link: Uuid ) -> Result<Json> {
	let shown = ranges_of( tx , link )?.into_iter().map( |( from , range )| {
		Json::object( [ ( "from" , from.into() ) , ( "to" , range.to.into() ) , ( "key" , range.key.into() ) ] )
	});
	Ok( Json::List( shown.collect() ) )
}
