//! Exports and imports for commands on the machine: what the running host does, and what the owner
//! reads there.

use std::fmt::Write as _;
use std::sync::Arc;
use std::thread::sleep;
use std::time::Duration;

use anyhow::{ Context as _ , Result , bail };
use serde_json::Value;

use super::{ ForApp , Moving , Wanted };
use crate::encryption::Uuid;
use crate::json::Json;

const LOOK_AGAIN: Duration = Duration::from_millis( 200 );

impl Wanted {
	/// Reads what a command wants: `app:<slug>` or just the slug, `collection:<name>`, or
	/// `doc:<collection>/<id>`.
	///
	/// # Errors
	///
	/// If one of them is something else, or there are two apps.
	pub fn read<'a>( all: impl IntoIterator<Item = &'a str> ) -> Result<Self> {
		let mut wanted = Self::default();
		for one in all {
			match one.split_once( ':' ).unwrap_or( ( "app" , one ) ) {
				( "app" , slug ) if !slug.is_empty() => {
					if wanted.app.replace( slug.to_owned() ).is_some() {
						bail!( "only one app fits in an export" );
					}
				}
				( "collection" , name ) if !name.is_empty() => {
					wanted.collections.insert( name.to_owned() );
				}
				( "doc" , doc ) => {
					let doc = doc.split_once( '/' );
					let ( collection , id ) = doc.context( "a doc is doc:<collection>/<id>" )?;
					wanted
						.docs
						.entry( collection.to_owned() )
						.or_default()
						.insert( id.to_owned() );
				}
				_ => bail!(
					"{one} is not app:<slug>, collection:<name> or doc:<collection>/<id>"
				) ,
			}
		}
		Ok( wanted )
	}
}

impl Moving {
	fn shown( &self , id: Uuid ) -> Result<Value> {
		Ok( serde_json::from_str( &self.show_import( id , None )?.to_string() )? )
	}

	/// Waits until an import is no longer in this state.
	fn after( &self , id: Uuid , state: &str ) -> Result<Value> {
		loop {
			let shown = self.shown( id )?;
			if shown[ "state" ] != state {
				return Ok( shown );
			}
			sleep( LOOK_AGAIN );
		}
	}

	/// Opens one that a command has brought, and says what is in it. One that does not open is
	/// not kept.
	///
	/// # Errors
	///
	/// If it does not open, and those of the disk.
	pub fn open_for_command( self: &Arc<Self> , id: Uuid , phrase: &str ) -> Result<Json> {
		self.open_import( id , phrase )?;
		let shown = self.after( id , "opening" )?;
		if let Some( problem ) = shown[ "problem" ].as_str() {
			// It is still marked for a moment after it says how it went.
			while self.is_busy( id ) {
				sleep( LOOK_AGAIN );
			}
			self.remove_import( id )?;
			bail!( "it does not open: {problem}" );
		}
		Ok( Json::object( [ ( "id" , id.into() ) , ( "said" , describe( &shown ).into() ) ] ) )
	}

	/// Takes one in, and says how that went. A host that nobody has set up becomes the one of the
	/// owner in it.
	///
	/// # Errors
	///
	/// If there is another app with its slug and nobody said what to do, and those of the disk.
	pub fn take_for_command(
		self: &Arc<Self> ,
		id: Uuid ,
		for_app: Option<ForApp> ,
	) -> Result<String> {
		let is_new = self.engine.host().people.instance_names().is_empty();
		if is_new {
			self.take_over( id )?;
		}
		let app = &self.shown( id )?[ "app" ];
		let for_app = match for_app {
			Some( for_app ) => for_app ,
			None if app.is_null() || app[ "is_same" ] == true => ForApp::Skip ,
			None if app[ "is_here" ] == true => bail!(
				"an app with the slug {} is here, and its settings are others. Say --replace, --as <slug> \
				or --data-only" ,
				app[ "slug" ].as_str().unwrap_or_default()
			) ,
			None => ForApp::Add( None ) ,
		};
		self.take( id , for_app )?;
		let shown = self.after( id , "taking" )?;
		if let Some( problem ) = shown[ "problem" ].as_str() {
			bail!( "not all of it was taken: {problem}" );
		}
		let mut said = format!( "Took {} docs" , shown[ "added" ] );
		let waiting = total( &shown , "waiting" ) + total( &shown , "clashes" );
		if waiting > 0 {
			write!(
				said ,
				"\n{waiting} docs wait for a choice or for your browser: open Apps and then Import on the \
				host's own screen"
			)?;
		}
		if is_new {
			said += "\nThe host is yours now. Sign in with the recovery key";
		}
		Ok( said )
	}
}

fn total( shown: &Value , what: &str ) -> u64 {
	let all = shown[ "collections" ].as_array().into_iter().flatten();
	all.filter_map( |one| one[ what ].as_u64() ).sum()
}

fn names( list: &Value ) -> Option<String> {
	let names: Vec<_> = list.as_array()?.iter().filter_map( Value::as_str ).collect();
	( !names.is_empty() ).then( || names.join( ", " ) )
}

/// Says what is in an import, in lines for people.
fn describe( shown: &Value ) -> String {
	let text = |value: &Value| value.as_str().unwrap_or_default().to_owned();
	let mut lines = vec![ format!( "Made on {}" , text( &shown[ "made_at" ] ) ) ];
	let app = &shown[ "app" ];
	if let Some( name ) = app[ "name" ].as_str() {
		lines.push( match ( app[ "is_here" ].as_bool() , app[ "is_same" ].as_bool() ) {
			( _ , Some( true ) ) => format!( "App {name}: here, and the same" ) ,
			( Some( true ) , _ ) => format!( "App {name}: here, with other settings" ) ,
			_ => format!( "App {name}: new" ) ,
		});
		if let Some( missing ) = names( &app[ "missing" ] ) {
			lines.push( format!( "  code that comes along: {missing}" ) );
		}
		if let Some( problem ) = app[ "problem" ].as_str() {
			lines.push( format!( "  {problem}" ) );
		}
	}
	if let Some( secrets ) = names( &shown[ "secrets" ] ) {
		lines.push( format!( "Secrets that you have to give it: {secrets}" ) );
	}
	for one in shown[ "collections" ].as_array().into_iter().flatten() {
		let count = |what: &str| one[ what ].as_u64().unwrap_or( 0 );
		let mut parts = vec![ format!( "{} new" , count( "new" ) ) ];
		for ( what , words ) in [
			( "same" , "already here" ) ,
			( "clashes" , "different here" ) ,
			( "waiting" , "for your browser" ) ,
			( "closed" , "that nobody here can open" ) ,
		] {
			if count( what ) > 0 {
				parts.push( format!( "{} {words}" , count( what ) ) );
			}
		}
		let note = if one[ "is_blocked" ] == true { ". It is in the trash here" } else { "" };
		lines.push( format!( "Collection {}: {}{note}" , text( &one[ "name" ] ) , parts.join( ", " ) ) );
	}
	if shown[ "collections" ].is_null() {
		lines.push( "This host is not set up. It becomes the one of the owner in here".to_owned() );
	}
	lines.join( "\n" )
}

#[ cfg( test ) ]
mod tests {
	use super::*;

	#[ test ]
	fn wishes_are_read() {
		let all = [ "todo" , "collection:cards" , "doc:slides/a/b" , "doc:slides/c" ];
		let wanted = Wanted::read( all ).unwrap();
		assert_eq!( wanted.app.as_deref() , Some( "todo" ) );
		assert!( wanted.collections.contains( "cards" ) );
		assert_eq!( wanted.docs[ "slides" ].iter().collect::<Vec<_>>() , [ "a/b" , "c" ] );
		for wrong in [ &[ "a" , "app:b" ][ .. ] , &[ "doc:slides" ] , &[ "file:a" ] , &[ "" ] ] {
			assert!( Wanted::read( wrong.iter().copied() ).is_err() , "{wrong:?}" );
		}
	}
}
