//! The keys of connectors, with which only Claude comes in, and what it finds with one.

use std::collections::{ BTreeMap , BTreeSet };
use std::sync::Arc;

use anyhow::Result;
use serde::{ Deserialize , Serialize };

use super::{ ApiKeys , KeyKind , MOST_NAMED , Opens , Record , Whose };
use crate::encryption::Uuid;
use crate::json::Json;
use crate::people::Member;
use crate::pieces::{ Piece , PieceKind };
use crate::wire::{ Access , Caller , Failure , Input , SignedIn };

/// What only the key of a connector has.
#[ derive( Clone , Debug , PartialEq , Eq , Serialize , Deserialize ) ]
pub( super ) struct Connector {
	/// What the key starts with. The place for that in the record stays empty, so that a program from
	/// before connectors, which does not know what is in here, takes no such key.
	pub scope: String ,
	/// The only apps that it is for, if it is for several and not for all.
	#[ serde( default ) ]
	pub apps: Option<BTreeSet<Uuid>> ,
	/// Whether it can look after the host.
	#[ serde( default ) ]
	pub as_owner: bool ,
}

/// Everything that a connector reaches right now.
pub( crate ) struct Reachable {
	/// What the history calls it.
	pub name: String ,
	/// The only app that it is for.
	pub app: Option<Uuid> ,
	pub as_owner: bool ,
	pub accounts: Vec<Account> ,
}

pub( crate ) struct Account {
	pub id: Uuid ,
	pub name: String ,
	/// The name of its instance.
	pub instance: String ,
	pub apps: Vec<App> ,
}

pub( crate ) struct App {
	pub id: Uuid ,
	pub slug: String ,
	pub name: String ,
	pub description: Option<String> ,
	/// What its pages say about their collections, or nothing.
	pub guide: String ,
	pub collections: BTreeMap<String , Access> ,
	/// By their full names.
	pub lambdas: BTreeMap<String , Arc<Piece>> ,
}

impl Record {
	/// What logs and the history call a key.
	pub( super ) fn shown_name( &self ) -> String {
		match &self.connector {
			Some( _ ) => format!( "Claude · {}" , self.name ) ,
			None => self.name.clone() ,
		}
	}
}

impl ApiKeys {
	/// What the key of a connector reaches, or nothing if there is no such key.
	pub( crate ) fn connector( &self , key: &str ) -> Result<Option<Reachable>> {
		let Some( ( id , record ) ) = self.find( key )? else { return Ok( None ) };
		let Some( connector ) = &record.connector else { return Ok( None ) };
		self.note_use( id , &record )?;
		let mut accounts = Vec::new();
		for id in &record.accounts {
			let member = self.people.member_in( *id )?;
			let Some( instance ) = self.people.instance( member.instance ) else { continue };
			// Whoever left keeps the key, and it finds nothing there any more.
			if member.is_over {
				continue;
			}
			accounts.push( Account {
				id: *id ,
				apps: self.apps_of( &record , &member )? ,
				name: member.name ,
				instance: instance.name().clone() ,
			});
		}
		let as_owner = connector.as_owner && self.people.is_owner( record.person )?;
		Ok( Some( Reachable {
			name: record.shown_name() ,
			app: record.opens.app ,
			as_owner ,
			accounts ,
		}))
	}

	fn apps_of( &self , record: &Record , member: &Member ) -> Result<Vec<App>> {
		let pieces = self.apps.pieces();
		let mut found = Vec::new();
		// What the app says about its collections names all of them.
		let whole = if record.opens.collections.is_some() {
			self.apps.reached_by( member )?
		} else {
			Vec::new()
		};
		for app in self.reached( record , member )? {
			let ( description , mut guide ) = self.apps.told_of( app.id );
			let all = whole.iter().find( |one| one.id == app.id );
			if all.is_some_and( |all| all.collections.len() > app.collections.len() ) {
				guide.clear();
			}
			// Each is there with all its names.
			let lambdas =
				app.lambdas.iter().filter_map( |name| pieces.find( name , PieceKind::Lambda ).ok() );
			found.push( App {
				id: app.id ,
				lambdas: lambdas.map( |lambda| ( lambda.name.clone() , lambda ) ).collect() ,
				slug: app.slug ,
				name: app.name ,
				description ,
				guide ,
				collections: app.collections ,
			});
		}
		found.sort_by( |one , other| one.slug.cmp( &other.slug ) );
		Ok( found )
	}

	/// Lets a connector look after the host, if that was ticked and its person is still the owner.
	/// There is no session behind it, so nothing that needs one works.
	pub( super ) fn as_owner( &self , id: Uuid , record: &Record ) -> Result<Caller> {
		let is_ticked = record.connector.as_ref().is_some_and( |connector| connector.as_owner );
		if !is_ticked || !self.people.is_owner( record.person )? {
			let message = "This connector cannot do anything as the owner.";
			return Err( Failure::key_not_allowed( message ).into() );
		}
		self.note_use( id , record )?;
		Ok( Caller::Session( SignedIn { session: id , person: record.person } ) )
	}

	/// Reads what is only for connectors.
	pub( super ) fn read_connector(
		&self ,
		input: &Input ,
		whose: &Whose ,
		( accounts , opens ): ( &[ Member ] , &Opens ) ,
		scope: &str ,
	) -> Result<Option<Connector>> {
		let ( as_owner , apps ) = ( input.flag( "as_owner" )? , input.optional_texts( "apps" )? );
		if !input.flag( "connector" )? {
			if as_owner || apps.is_some() {
				let message = "Only a connector has apps and as_owner.";
				return Err( Failure::bad_input( "connector" , message ).into() );
			}
			return Ok( None );
		}
		if input.flag( "only_releases" )?
			|| input.value( "ends" ).is_some_and( |ends| *ends != Json::Null )
		{
			let message = "A connector has no last day, and does more than read releases.";
			return Err( Failure::bad_input( "connector" , message ).into() );
		}
		if opens.app.is_some() && ( accounts.len() != 1 || as_owner || apps.is_some() ) {
			let message = "A connector for one app has one account and nothing else.";
			return Err( Failure::bad_input( "app" , message ).into() );
		}
		if as_owner && ( whose.kind != KeyKind::Api || !self.people.is_owner( whose.person )? ) {
			let message = "Only the owner can let Claude look after the host.";
			return Err( Failure::not_allowed( message ).into() );
		}
		let read = |text: &String| {
			let wrong = |_| Failure::bad_input( "apps" , "apps must have the IDs of apps." );
			text.parse::<Uuid>().map_err( wrong )
		};
		let apps = apps.map( |all| all.iter().map( read ).collect::<Result<BTreeSet<_> , _>>() );
		let apps = apps.transpose()?;
		if apps.as_ref().is_some_and( |apps| apps.len() > MOST_NAMED ) {
			return Err( Failure::bad_input( "apps" , "These are too many." ).into() );
		}
		Ok( Some( Connector { scope: scope.to_owned() , apps , as_owner } ) )
	}
}
