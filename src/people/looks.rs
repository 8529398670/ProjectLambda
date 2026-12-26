//! How the screens look to someone and which keys they use, on all their devices.
//!
//! The shell knows the themes that come with the host and works out the colors, so here only
//! the form is checked.

use std::collections::BTreeMap;

use anyhow::Result;
use serde::{ Deserialize , Serialize };

use super::{ Account , People };
use crate::encryption::Uuid;
use crate::json::Json;
use crate::names;
use crate::store::{ ACCOUNTS , LOOKS , Tx , WriteTx };
use crate::wire::{ Call , Failure , Input };

/// How many themes of their own someone can have.
const MOST_THEMES: usize = 40;
/// How many shortcuts someone can change, in all apps together.
const MOST_SHORTCUTS: usize = 1000;
/// How long an ID of a theme or a shortcut can be, and the keys of one.
const LONGEST_ID: usize = 60;
const LONGEST_KEYS: usize = 40;

/// What the shortcuts of the host itself are under, where others have the ID of their app.
const OF_HOST: &str = "host";

#[ derive( Clone , Debug , Default , Serialize , Deserialize ) ]
#[ serde( default ) ]
pub( super ) struct Look {
	/// The ID of the theme, or empty for the usual one.
	theme: String ,
	themes: Vec<Theme> ,
	/// The keys by the app and the ID of the shortcut. Empty ones are switched off.
	shortcuts: BTreeMap<String , BTreeMap<String , String>> ,
}

#[ derive( Clone , Debug , Default , Serialize , Deserialize ) ]
#[ serde( default ) ]
struct Theme {
	id: String ,
	name: String ,
	is_dark: bool ,
	accent: String ,
	second: String ,
	background: Option<String> ,
	surface: Option<String> ,
}

impl Theme {
	fn read( input: &Input ) -> Result<Self , Failure> {
		let wrong = |message: &str| Failure::bad_input( "themes" , message );
		let color = |name: &str| match input.optional_text( name )? {
			None => Ok( None ) ,
			Some( color ) if is_color( color ) => Ok( Some( color.to_owned() ) ) ,
			Some( _ ) => Err( wrong( &format!( "{name} must be a color such as #1f5fd6." ) ) ) ,
		};
		let needed = |name: &str| {
			color( name )?.ok_or_else( || wrong( &format!( "Every theme needs the color {name}." ) ) )
		};
		let is_dark = match input.text( "mode" )? {
			"dark" => true ,
			"light" => false ,
			_ => return Err( wrong( "mode must be light or dark." ) ) ,
		};
		Ok( Self {
			id: read_id( input , "id" )?.to_owned() ,
			name: names::clean( input.text( "name" )? )
				.ok_or_else( || wrong( "Every theme needs a name of at most 80 characters." ) )? ,
			is_dark ,
			accent: needed( "accent" )? ,
			second: needed( "second" )? ,
			background: color( "background" )? ,
			surface: color( "surface" )? ,
		} )
	}

	fn to_json( &self ) -> Json {
		Json::object( [
			( "id" , self.id.as_str().into() ) ,
			( "name" , self.name.as_str().into() ) ,
			( "mode" , if self.is_dark { "dark" } else { "light" }.into() ) ,
			( "accent" , self.accent.as_str().into() ) ,
			( "second" , self.second.as_str().into() ) ,
			( "background" , self.background.clone().into() ) ,
			( "surface" , self.surface.clone().into() ) ,
		] )
	}
}

impl Look {
	/// What the shell gets, with the shortcuts of the host and of one app.
	fn to_json( &self , app: Option<Uuid> ) -> Json {
		let chosen = |of: &str| {
			let keys = self.shortcuts.get( of ).into_iter().flatten();
			Json::Object( keys.map( |( id , keys )| ( id.clone() , keys.as_str().into() ) ).collect() )
		};
		let of_app = app.map( |app| [ ( "app" , app.into() ) , ( "of_app" , chosen( &app.to_string() ) ) ] );
		let fields = [
			( "theme" , self.theme.as_str().into() ) ,
			( "themes" , Json::List( self.themes.iter().map( Theme::to_json ).collect() ) ) ,
			( "of_host" , chosen( OF_HOST ) ) ,
		];
		Json::object( fields.into_iter().chain( of_app.into_iter().flatten() ) )
	}
}

impl People {
	/// How everything looks to an account, for the shell.
	///
	/// # Errors
	///
	/// Those of the disk.
	pub fn look_of( &self , account: Uuid , app: Option<Uuid> ) -> Result<Json> {
		self.database.view( |tx| {
			let found: Option<Account> = tx.get( ACCOUNTS , account.as_bytes() )?;
			let place = found.map( |found| place_of( tx , found.person ) ).transpose()?.flatten();
			let look: Option<Look> = tx.get( LOOKS , place.unwrap_or( account ).as_bytes() )?;
			Ok( look.unwrap_or_default().to_json( app ) )
		} )
	}

	/// The same for whoever is signed in. There is none before setup.
	pub( super ) fn own_look( &self , person: Uuid ) -> Result<Json> {
		match self.database.view( |tx| place_of( tx , person ) )? {
			Some( account ) => self.look_of( account , None ) ,
			None => Ok( Json::Null ) ,
		}
	}

	/// Saves which theme someone uses, and all of their own.
	pub( super ) fn save_look( &self , call: &Call , input: &Input ) -> Result<Json> {
		let theme = match input.optional_text( "theme" )? {
			Some( _ ) => read_id( input , "theme" )?.to_owned() ,
			None => String::new() ,
		};
		let themes = input.objects( "themes" )?;
		if themes.len() > MOST_THEMES {
			let message = format!( "There can be {MOST_THEMES} themes at most." );
			return Err( Failure::bad_input( "themes" , &message ).into() );
		}
		let themes = themes.iter().map( Theme::read ).collect::<Result<Vec<_> , _>>()?;
		let is_twice = |at: usize| themes[ ..at ].iter().any( |other| other.id == themes[ at ].id );
		if ( 0..themes.len() ).any( is_twice ) {
			return Err( Failure::bad_input( "themes" , "Two themes have the same ID." ).into() );
		}
		self.change_look( call , None , |look| {
			( look.theme , look.themes ) = ( theme , themes );
			Ok( () )
		} )
	}

	/// Saves the keys of one shortcut. Without any it has its usual ones again.
	pub( super ) fn save_shortcut( &self , call: &Call , input: &Input ) -> Result<Json> {
		let app = input.optional_text( "app" )?.map( str::parse::<Uuid> ).transpose();
		let app = app.map_err( |_| Failure::bad_input( "app" , "app must be the ID of an app." ) )?;
		let of = app.map_or_else( || OF_HOST.to_owned() , |app| app.to_string() );
		let id = read_id( input , "id" )?.to_owned();
		let keys = input.optional_text( "keys" )?.map( str::to_owned );
		if keys
			.as_ref()
			.is_some_and( |keys| keys.len() > LONGEST_KEYS || keys.contains( char::is_control ) )
		{
			return Err( Failure::bad_input( "keys" , "These are no keys." ).into() );
		}
		self.change_look( call , app , |look| {
			let own = look.shortcuts.entry( of ).or_default();
			match keys {
				Some( keys ) => own.insert( id , keys ) ,
				None => own.remove( &id ) ,
			};
			look.shortcuts.retain( |_ , own| !own.is_empty() );
			if look.shortcuts.values().map( BTreeMap::len ).sum::<usize>() > MOST_SHORTCUTS {
				let message = format!( "At most {MOST_SHORTCUTS} shortcuts can be changed." );
				return Err( Failure::bad_input( "id" , &message ) );
			}
			Ok( () )
		} )
	}

	fn change_look(
		&self ,
		call: &Call ,
		app: Option<Uuid> ,
		change: impl FnOnce( &mut Look ) -> Result<() , Failure> ,
	) -> Result<Json> {
		let person = call.signed_in()?.person;
		self.database.update( |tx| {
			let account = place_of( tx , person )?.ok_or_else( Failure::not_set_up )?;
			let mut look: Look = tx.get( LOOKS , account.as_bytes() )?.unwrap_or_default();
			change( &mut look )?;
			tx.put( LOOKS , account.as_bytes() , &look )?;
			Ok( look.to_json( app ) )
		} )
	}
}

/// The account that has the look of a person. It is the same in all of theirs.
fn place_of( tx: &Tx , person: Uuid ) -> Result<Option<Uuid>> {
	let mut first = None;
	for ( place , account ) in tx.all::<Account>( ACCOUNTS )? {
		if account.person == person {
			let id = Uuid::from_slice( &place )?;
			if tx.get::<Look>( LOOKS , &place )?.is_some() {
				return Ok( Some( id ) );
			}
			first.get_or_insert( id );
		}
	}
	Ok( first )
}

/// Leaves the look of a person with another of their accounts, because this one goes.
pub( super ) fn hand_on( tx: &WriteTx , person: Uuid , account: Uuid ) -> Result<()> {
	let Some( look ) = tx.get::<Look>( LOOKS , account.as_bytes() )? else { return Ok( () ) };
	tx.delete( LOOKS , account.as_bytes() )?;
	let all = tx.all::<Account>( ACCOUNTS )?;
	let other =
		all.iter().find( |( place , one )| one.person == person && *place != account.as_bytes() );
	other.map_or( Ok( () ) , |( place , _ )| tx.put( LOOKS , place , &look ) )
}

fn read_id<'a>( input: &'a Input , name: &str ) -> Result<&'a str , Failure> {
	let id = input.text( name )?;
	let good = ( 1..=LONGEST_ID ).contains( &id.len() ) && names::is_plain( id );
	let message = "An ID has lowercase letters, digits, - and _.";
	good.then_some( id ).ok_or_else( || Failure::bad_input( name , message ) )
}

fn is_color( text: &str ) -> bool {
	text.strip_prefix( '#' ).is_some_and( |hex| {
		hex.len() == 6 && hex.bytes().all( |digit| matches!( digit , b'0'..=b'9' | b'a'..=b'f' ) )
	} )
}
