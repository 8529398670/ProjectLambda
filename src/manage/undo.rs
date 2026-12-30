//! Undo and redo on the owner's own screens: apps, collections and repos. Each change is kept as
//! the settings before and after it, and goes back only if they are still the ones after it.

use anyhow::Result;
use jiff::{ SignedDuration , Timestamp };
use serde::{ Deserialize , Serialize };

use super::repos::settings_of;
use super::{ Manage , optional_id };
use crate::config::edit::New;
use crate::encryption::Uuid;
use crate::json::{ Json , Object };
use crate::store::{ SETTING_CHANGES , Tx };
use crate::wire::{ Call , Failure , Input };

/// For how long a change can be taken back, and how many of them.
const KEPT_FOR: SignedDuration = SignedDuration::from_hours( 30 * 24 );
const MOST: usize = 500;

/// The verbs whose changes can be taken back.
const VERBS: [ &str; 10 ] = [
	"apps.go_back" ,
	"apps.remove" ,
	"apps.save" ,
	"collections.remove" ,
	"collections.save" ,
	"imports.take" ,
	"repos.add" ,
	"repos.change" ,
	"repos.remove" ,
	"trash.restore" ,
];

/// What a change is about.
#[ derive( Clone , Debug , PartialEq , Eq , Serialize , Deserialize ) ]
pub( super ) enum Subject {
	App( Uuid ) ,
	Collection {
		instance: Uuid ,
		id: Uuid ,
	} ,
	/// By its name, as it has nothing else.
	Repo( String ) ,
	/// What an import has added.
	Import( Uuid ) ,
}

/// The settings of something, and what it is called.
#[ derive( Clone , Debug , PartialEq , Eq , Serialize , Deserialize ) ]
struct State {
	name: String ,
	text: String ,
}

#[ derive( Clone , Debug , Serialize , Deserialize ) ]
struct Change {
	person: Uuid ,
	at: Timestamp ,
	browser: String ,
	subject: Subject ,
	/// Without one it was not there.
	before: Option<State> ,
	after: Option<State> ,
	is_undone: bool ,
	/// Whether it could not go back, so that the next press is about what was before it.
	is_passed: bool ,
}

/// What a verb is about to change.
pub( super ) struct Watched {
	/// There is none if it makes something new.
	subject: Option<Subject> ,
	before: Option<State> ,
}

fn read_direction( input: &Input ) -> Result<bool , Failure> {
	match input.text( "direction" )? {
		"undo" => Ok( true ) ,
		"redo" => Ok( false ) ,
		_ => Err( Failure::bad_input( "direction" , "direction must be undo or redo." ) ) ,
	}
}

fn number_of( place: &[ u8 ] ) -> Result<u64> {
	Ok( u64::from_be_bytes( place.try_into()? ) )
}

/// The next change to take back, or to make again.
fn next( tx: &Tx , person: Uuid , is_undo: bool ) -> Result<Option<( Vec<u8> , Change )>> {
	let mut all = tx.all::<Change>( SETTING_CHANGES )?;
	all.retain( |( _ , one )| one.person == person && !one.is_passed && one.is_undone != is_undo );
	Ok( if is_undo { all.pop() } else { all.into_iter().next() } )
}

fn input_of( fields: impl IntoIterator<Item = ( &'static str , Json )> ) -> Input {
	Input::from(
		fields.into_iter().map( |( name , value )| ( name.to_owned() , value ) ).collect::<Object>() ,
	)
}

/// Fails with what a verb of a screen says is wrong.
fn check( answer: &Json ) -> Result<()> {
	let Json::Object( answer ) = answer else { return Ok( () ) };
	let first = match answer.get( "problems" ) {
		Some( Json::List( problems ) ) => match problems.first() {
			Some( Json::Object( problem ) ) => problem.get( "message" ) ,
			_ => None ,
		} ,
		_ => answer.get( "problem" ) ,
	};
	match first {
		Some( Json::Text( message ) ) => Err( Failure::not_possible( message ).into() ) ,
		_ => Ok( () ) ,
	}
}

impl Manage {
	/// Looks at what a verb is about to change. What is wrong with its input it says itself.
	pub( super ) fn watch( &self , verb: &str , input: &Input ) -> Result<Option<Watched>> {
		if !VERBS.contains( &verb ) {
			return Ok( None );
		}
		let Some( subject ) = self.subject( verb , input )? else {
			return Ok( Some( Watched { subject: None , before: None } ) );
		};
		let before = self.state( &subject )?;
		Ok( Some( Watched { subject: Some( subject ) , before } ) )
	}

	/// What the thing is called that a verb is about to change.
	pub( super ) fn name_of(
		&self ,
		watched: Option<&Watched> ,
		input: &Input ,
	) -> Result<Option<String>> {
		if let Some( before ) = watched.and_then( |watched| watched.before.as_ref() ) {
			return Ok( Some( before.name.clone() ) );
		}
		if let Some( Json::Text( name ) ) = input.value( "name" ) {
			return Ok( Some( name.clone() ) );
		}
		let Ok( Some( id ) ) = optional_id( input , "id" ) else { return Ok( None ) };
		let removed = self.keeping.all()?.into_iter().find( |one| one.id == id );
		if let Some( removed ) = removed {
			return Ok( Some( removed.name ) );
		}
		let all = self.people().instances();
		let instance = all.iter().find( |one| one.id == id ).map( |one| one.name() );
		let mut collections = all.iter().filter_map( |one| one.collections.by_id( id ) );
		Ok( instance.or_else( || Some( collections.next()?.name.clone() ) ) )
	}

	fn subject( &self , verb: &str , input: &Input ) -> Result<Option<Subject>> {
		if verb.starts_with( "repos." ) {
			return Ok( Some( Subject::Repo( input.text( "name" )?.to_owned() ) ) );
		}
		let Some( id ) = optional_id( input , "id" )? else { return Ok( None ) };
		if verb.starts_with( "imports." ) {
			return Ok( Some( Subject::Import( id ) ) );
		}
		if verb.starts_with( "apps." ) {
			return Ok( Some( Subject::App( id ) ) );
		}
		if verb.starts_with( "collections." ) {
			return Ok( Some( Subject::Collection { instance: self.instance( input )?.id , id } ) );
		}
		let found = self.keeping.all()?.into_iter().find( |one| one.id == id );
		Ok( found.and_then( |found| match ( found.kind , found.instance ) {
			// The trash alone takes that back.
			( "instance" , _ ) => None ,
			( _ , Some( instance ) ) => Some( Subject::Collection { instance: instance.id , id } ) ,
			( "app" , None ) => Some( Subject::App( id ) ) ,
			( _ , None ) => Some( Subject::Repo( found.name ) ) ,
		}))
	}

	fn state( &self , subject: &Subject ) -> Result<Option<State>> {
		Ok( match subject {
			Subject::App( id ) => {
				let found = self.apps().shown()?.into_iter().find( |app| app.id == *id );
				found.map( |app| State { name: app.name , text: app.text } )
			}
			Subject::Collection { instance , id } => {
				let Some( instance ) = self.people().instance( *instance ) else { return Ok( None ) };
				match instance.collections.by_id( *id ) {
					Some( found ) => {
						let text = instance.collections.text( *id )?;
						Some( State { name: found.name.clone() , text } )
					}
					None => None ,
				}
			}
			Subject::Import( id ) => {
				let found = self.moving.is_taken( *id )?.filter( |( _ , is_taken )| *is_taken );
				found.map( |( name , _ )| State { name , text: "taken".to_owned() } )
			}
			Subject::Repo( name ) => {
				let found = self.repos()?.into_iter().find( |repo| repo.name == *name );
				let text = found
					.map( |repo| serde_json::to_string( &settings_of( &repo ) ) )
					.transpose()?;
				text.map( |text| State { name: name.clone() , text } )
			}
		})
	}

	/// Keeps what a verb changed.
	pub( super ) fn note(
		&self ,
		call: &Call ,
		watched: Watched ,
		input: &Input ,
		answer: &Json ,
	) -> Result<()> {
		let subject = match watched.subject {
			Some( subject ) => subject ,
			None => match self.made( input , answer )? {
				Some( subject ) => subject ,
				None => return Ok( () ) ,
			} ,
		};
		let after = self.state( &subject )?;
		if after == watched.before {
			return Ok( () );
		}
		let now = Timestamp::now();
		let change = Change {
			person: call.signed_in()?.person ,
			at: now ,
			browser: call.about.browser.clone() ,
			subject ,
			before: watched.before ,
			after ,
			is_undone: false ,
			is_passed: false ,
		};
		self.people().database().update( |tx| {
			let all = tx.all::<Change>( SETTING_CHANGES )?;
			let last = all.last().map_or( 0 , |( place , _ )| {
				u64::from_be_bytes( place.as_slice().try_into().unwrap_or_default() )
			});
			let too_many = ( all.len() + 1 ).saturating_sub( MOST );
			for ( at , ( place , one ) ) in all.iter().enumerate() {
				// What was undone cannot be done again on top of something new.
				let is_over = one.is_undone && one.person == change.person;
				if is_over || at < too_many || one.at < now - KEPT_FOR {
					tx.delete( SETTING_CHANGES , place )?;
				}
			}
			tx.put( SETTING_CHANGES , &( last + 1 ).to_be_bytes() , &change )
		})
	}

	/// What a verb made that had nothing to change.
	fn made( &self , input: &Input , answer: &Json ) -> Result<Option<Subject>> {
		let Json::Object( answer ) = answer else { return Ok( None ) };
		if let Some( Json::Object( app ) ) = answer.get( "app" ) {
			let slug = app.get( "slug" );
			let found = self
				.apps()
				.shown()?
				.into_iter()
				.find( |one| slug == Some( &one.slug.as_str().into() ) );
			return Ok( found.map( |app| Subject::App( app.id ) ) );
		}
		let Some( Json::Text( id ) ) = answer.get( "id" ) else { return Ok( None ) };
		Ok( Some( Subject::Collection { instance: self.instance( input )?.id , id: id.parse()? } ) )
	}

	/// Takes back the last change, or makes it again, and says what it was.
	pub( super ) fn take_back( &self , call: &Call , input: &Input ) -> Result<Json> {
		let is_undo = read_direction( input )?;
		let Some( to ) = input.optional_number( "to" )? else {
			return self.take_one( call , is_undo );
		};
		// Up to a point, which stays as it is. What cannot go back is passed over.
		let person = call.signed_in()?.person;
		let ( mut count , mut passed ) = ( 0_u64 , 0_u64 );
		loop {
			let found = self.people().database().view( |tx| next( tx , person , is_undo ) )?;
			let is_wanted = |place: &[ u8 ]| {
				number_of( place )
					.is_ok_and( |number| if is_undo { number > to } else { number <= to } )
			};
			if !found.is_some_and( |( place , _ )| is_wanted( &place ) ) {
				return Ok( Json::object( [ ( "count" , count.into() ) , ( "passed" , passed.into() ) ] ) );
			}
			match self.take_one( call , is_undo ) {
				Ok( _ ) => count += 1 ,
				Err( error ) => match error.downcast_ref::<Failure>() {
					Some( failure ) if failure.code == "cannot_undo" => passed += 1 ,
					_ => return Err( error ) ,
				} ,
			}
		}
	}

	/// Gives the changes of these screens, the last one first.
	pub( super ) fn setting_changes( &self , call: &Call , _: &Input ) -> Result<Json> {
		let person = call.signed_in()?.person;
		let all = self.people().database().view( |tx| tx.all::<Change>( SETTING_CHANGES ) )?;
		let mut items = Vec::new();
		for ( place , one ) in all.into_iter().rev().filter( |( _ , one )| one.person == person ) {
			let kind = match one.subject {
				Subject::App( _ ) => "app" ,
				Subject::Collection { .. } => "collection" ,
				Subject::Repo( _ ) => "repo" ,
				Subject::Import( _ ) => "import" ,
			};
			let what = match ( &one.before , &one.after ) {
				( None , _ ) => "added" ,
				( _ , None ) => "removed" ,
				_ => "changed" ,
			};
			let name = one.after.or( one.before ).map( |state| state.name );
			items.push( Json::object( [
				( "number" , number_of( &place )?.into() ) ,
				( "kind" , kind.into() ) ,
				( "what" , what.into() ) ,
				( "name" , name.into() ) ,
				( "at" , one.at.into() ) ,
				( "browser" , one.browser.as_str().into() ) ,
				( "is_here" , ( one.browser == call.about.browser ).into() ) ,
				( "is_undone" , one.is_undone.into() ) ,
			]));
		}
		Ok( Json::object( [ ( "items" , Json::List( items ) ) ] ) )
	}

	fn take_one( &self , call: &Call , is_undo: bool ) -> Result<Json> {
		let person = call.signed_in()?.person;
		let database = self.people().database();
		let found = database.view( |tx| next( tx , person , is_undo ) )?;
		let ( place , change ) = found.ok_or_else( Failure::nothing_to_undo )?;
		let ( from , to ) = if is_undo {
			( change.after.clone() , change.before.clone() )
		} else {
			( change.before.clone() , change.after.clone() )
		};
		let note = |work: fn( &mut Change , bool )| {
			database.update( |tx| {
				tx.change( SETTING_CHANGES , &place , |one: &mut Change| work( one , is_undo ) )
			})
		};
		if self.state( &change.subject )? != from || !self.can_put( &change.subject , &from , &to )? {
			note( |one , _| one.is_passed = true )?;
			return Err( Failure::cannot_undo().into() );
		}
		self.put( call , &change.subject , from.as_ref() , to.as_ref() )?;
		note( |one , is_undo| one.is_undone = is_undo )?;
		let name = to.or( from ).map( |state| state.name );
		Ok( Json::object( [
			( "name" , name.into() ) ,
			( "browser" , change.browser.as_str().into() ) ,
			( "is_here" , ( change.browser == call.about.browser ).into() ) ,
		]))
	}

	/// Whether something that has to come back is still in the trash.
	fn can_put(
		&self ,
		subject: &Subject ,
		from: &Option<State> ,
		to: &Option<State> ,
	) -> Result<bool> {
		if let Subject::Import( id ) = subject {
			return Ok( self.moving.is_taken( *id )?.is_some() );
		}
		Ok( from.is_some() || to.is_none() || self.in_trash( subject )?.is_some() )
	}

	fn in_trash( &self , subject: &Subject ) -> Result<Option<Uuid>> {
		let mut all = self.keeping.all()?.into_iter();
		let found = all.find( |one| match subject {
			Subject::App( id ) | Subject::Collection { id , .. } => one.id == *id ,
			Subject::Repo( name ) => one.kind == "repo" && one.name == *name ,
			Subject::Import( _ ) => false ,
		});
		Ok( found.map( |one| one.id ) )
	}

	/// Does it with the verbs of the screens, so that all their rules count.
	fn put(
		&self ,
		call: &Call ,
		subject: &Subject ,
		from: Option<&State> ,
		to: Option<&State> ,
	) -> Result<()> {
		if let Subject::Import( id ) = subject {
			return match to {
				Some( _ ) => self.moving.take_again( *id ) ,
				None => self.moving.undo_import( *id ).map( drop ) ,
			};
		}
		let mut fields = match subject {
			Subject::App( id ) => vec![ ( "id" , ( *id ).into() ) ] ,
			Subject::Collection { instance , id } => {
				vec![ ( "id" , ( *id ).into() ) , ( "instance" , ( *instance ).into() ) ]
			}
			Subject::Repo( name ) => vec![ ( "name" , name.as_str().into() ) ] ,
			// It was handled above.
			Subject::Import( _ ) => return Ok( () ) ,
		};
		let answer = match ( subject , from , to ) {
			( _ , None , None ) => return Ok( () ) ,
			( _ , None , Some( _ ) ) => {
				let id = self.in_trash( subject )?.ok_or_else( Failure::cannot_undo )?;
				self.restore_removed( call , &input_of( [ ( "id" , id.into() ) ] ) )?
			}
			( Subject::App( _ ) , Some( _ ) , None ) => self.remove_app( call , &input_of( fields ) )? ,
			( Subject::Collection { .. } , Some( _ ) , None ) => {
				self.remove_collection( call , &input_of( fields ) )?
			}
			( Subject::Repo( _ ) | Subject::Import( _ ) , Some( _ ) , None ) => {
				self.remove_repo( call , &input_of( fields ) )?
			}
			( Subject::Repo( name ) , Some( from ) , Some( to ) ) => self.put_repo( name , from , to )? ,
			( _ , Some( from ) , Some( to ) ) => {
				fields.push( ( "base" , from.text.as_str().into() ) );
				fields.push( ( "text" , to.text.as_str().into() ) );
				if matches!( subject , Subject::App( _ ) ) {
					self.save_app( call , &input_of( fields ) )?
				} else {
					self.save_collection( call , &input_of( fields ) )?
				}
			}
		};
		check( &answer )
	}

	fn put_repo( &self , name: &str , from: &State , to: &State ) -> Result<Json> {
		type Settings = Vec<( String , String , bool )>;
		let read = |state: &State| serde_json::from_str::<Settings>( &state.text );
		let ( from , to ) = ( read( from )? , read( to )? );
		let mut changes: Vec<( &str , Option<New> )> = Vec::new();
		for ( key , value , is_text ) in to.iter().filter( |one| !from.contains( one ) ) {
			let value = value.clone();
			changes
				.push( ( key , Some( if *is_text { New::Text( value ) } else { New::Plain( value ) } ) ) );
		}
		for ( key , .. ) in from.iter().filter( |( key , .. )| to.iter().all( |( other , .. )| other != key ) )
		{
			changes.push( ( key , None ) );
		}
		let paths: Vec<_> = changes.iter().map( |( key , _ )| [ "repos" , name , *key ] ).collect();
		let changes = paths.iter().zip( &changes );
		let changes: Vec<_> = changes.map( |( path , ( _ , new ) )| ( &path[ .. ] , new.as_ref() ) ).collect();
		Ok( Json::object( [ ( "problem" , self.engine.change_repos( &changes )?.err().into() ) ] ) )
	}
}
