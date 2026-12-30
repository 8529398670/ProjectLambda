//! The keys of apps that run elsewhere, such as in a browser extension.

use anyhow::{ Context as _ , Result };
use jiff::SignedDuration;
use serde::{ Deserialize , Serialize };

use super::{ ApiKeys , KeyKind , Record , Whose , read_hash , read_opens };
use crate::clients::is_from;
use crate::json::Json;
use crate::keys::Credential;
use crate::wire::{ AskedByKey , Call , Failure , Input };

/// What only the key of a client has.
#[ derive( Clone , Debug , PartialEq , Eq , Serialize , Deserialize ) ]
pub( super ) struct Client {
	/// What the key starts with. As with a connector, a program from before clients takes no such key.
	pub scope: String ,
	/// As the app lists it.
	pub name: String ,
	/// The only place that it works from, as a browser says it. A program is in none.
	pub origin: Option<String> ,
}

impl ApiKeys {
	/// Makes the key of a client that waits for it. What it reaches is what the app lists for it, and
	/// of the collections only those that are ticked.
	pub( super ) fn make_for_client(
		&self ,
		call: &Call ,
		input: &Input ,
		whose: &Whose ,
		asked: &str ,
	) -> Result<Json> {
		let signed_in = call.signed_in()?;
		let wrong = |field: &str , message: &str| Failure::bad_input( field , message );
		let only = [ "app" , "apps" , "ends" , "lambdas" , "name" , "service" ];
		if let Some( field ) = only.into_iter().find( |field| input.value( field ).is_some() ) {
			return Err( wrong( field , "The app says that of its client." ).into() );
		}
		if input.flag( "connector" )? || input.flag( "as_owner" )? || input.flag( "only_releases" )? {
			return Err( wrong( "client" , "A key is for one of these only." ).into() );
		}
		let mut opens = read_opens( input )?;
		let accounts = input.optional_texts( "accounts" )?.unwrap_or_default();
		let account = match accounts.as_slice() {
			[ only ] => whose.accounts.iter().find( |one| one.id.to_string() == *only ) ,
			_ => None ,
		};
		let account =
			account.ok_or_else( || wrong( "accounts" , "Say which one account it is for." ) )?;
		let asked = self.clients.allow( asked , signed_in.person , account.id )?;
		opens.app = Some( asked.app );
		let now = self.people.time();
		let scope = account.instance.to_string();
		let ( credential , own ) = ( Credential::new( &scope ) , read_hash( input )? );
		let app = self.apps.name_of( asked.app ).context( "a client of no app" )?;
		let record = Record {
			hash: own.clone().unwrap_or_else( || credential.hash() ) ,
			scope: String::new() ,
			name: format!( "{app} · {}" , asked.name ) ,
			kind: KeyKind::Api ,
			person: whose.person ,
			accounts: [ account.id ].into() ,
			opens ,
			only_releases: false ,
			connector: None ,
			client: Some( Client { scope , name: asked.name , origin: asked.origin } ) ,
			made_by: signed_in.person ,
			made: now ,
			ends: Some( now + SignedDuration::try_from( self.settings.unused )? ) ,
			used: None ,
		};
		self.save_new( call , ( &credential , own.is_some() ) , &record )
	}

	/// A key of a client is good only from where it was asked for, as long as the app lists that, and
	/// any other key from no other site.
	pub( super ) fn check_origin(
		&self ,
		record: &Record ,
		asked: &AskedByKey<'_> ,
	) -> Result<() , Failure> {
		let Some( client ) = &record.client else {
			let is_good = asked.origin.is_none() || asked.is_own_origin;
			return if is_good { Ok( () ) } else { Err( Failure::wrong_origin() ) };
		};
		if client.origin.as_deref() != asked.origin {
			return Err( Failure::wrong_origin() );
		}
		let app = record.opens.app;
		let origins = app.map( |app| self.apps.origins_of( app , &client.name ) );
		if !is_from( &origins.unwrap_or_default() , asked.origin ) {
			let message = "The app does not list this client any more.";
			return Err( Failure::key_not_allowed( message ) );
		}
		Ok( () )
	}
}
