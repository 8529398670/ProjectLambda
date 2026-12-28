//! The `connected.*` verbs of the host's own screen, for the person who sits in front of it.

use std::collections::{ BTreeMap , BTreeSet };

use anyhow::Result;

use super::going::{ self , BACK , LASTS , Started };
use super::record::{ Connected , place_of };
use super::{ Services , lock , name_of };
use crate::apps::Reached;
use crate::config::{ Hidden , ServiceKind , has_all };
use crate::json::Json;
use crate::people::Member;
use crate::store::CONNECTED;
use crate::wire::{ Call , Failure , Input };

/// How many can be at a service at once, for the whole host.
const MOST_STARTED: usize = 500;
/// The longest key, in bytes.
const LONGEST_KEY: usize = 10_000;
/// The longest address of a view.
const LONGEST_VIEW: usize = 4000;

/// An account of whoever is signed in, and an app if one is named.
struct Asked {
	member: Member ,
	service: String ,
	app: Option<Reached> ,
}

impl Services {
	fn asked_by( &self , call: &Call , input: &Input ) -> Result<Asked> {
		let ( id , service ) = ( input.text( "account" )? , input.text( "service" )?.to_owned() );
		let mut all = self.people.accounts_of( call.signed_in()?.person )?.into_iter();
		let member = all.find( |one| one.id.to_string() == id );
		let member = member.ok_or_else( || Failure::not_found( "You have no such account." ) )?;
		let app = match input.optional_text( "app" )? {
			None => None ,
			Some( wanted ) => {
				let mut all = self.apps.reached_by( &member )?.into_iter();
				let app = all.find( |app| app.id.to_string() == wanted );
				Some( app.ok_or_else( || Failure::not_found( "You have no such app." ) )? )
			}
		};
		Ok( Asked { member , service , app } )
	}

	/// Changes what is connected, if there is anything.
	fn change( &self , asked: &Asked , work: impl FnOnce( &mut Connected ) ) -> Result<()> {
		let place = place_of( asked.member.id , &asked.service );
		self.people.database().update( |tx| {
			let one = tx.get::<Connected>( CONNECTED , &place )?;
			let mut one = one.ok_or_else( || Failure::not_found( "This is not connected." ) )?;
			work( &mut one );
			tx.put( CONNECTED , &place , &one )
		})
	}

	/// Lets another app use what is there.
	pub( super ) fn allow( &self , call: &Call , input: &Input ) -> Result<Json> {
		let asked = self.asked_by( call , input )?;
		let app = asked.app.as_ref().map( |app| app.id );
		let app = app.ok_or_else( || Failure::bad_input( "app" , "app is needed." ) )?;
		self.change( &asked , |one| {
			one.apps.insert( app );
		})?;
		Ok( Json::Null )
	}

	/// Gives the address of a service for somebody who said yes here.
	pub( super ) fn begin( &self , call: &Call , input: &Input ) -> Result<Json> {
		let asked = self.asked_by( call , input )?;
		let service = self.service( &asked.service )?;
		let ServiceKind::SignIn( sign_in ) = &service.kind else {
			return Err( Failure::not_supported( "This service gives out a key." ).into() );
		};
		let view = input.text( "view" )?;
		if view.len() > LONGEST_VIEW || !self.is_here( view ) {
			return Err(
				Failure::bad_input( "view" , "view must be an address of this host." ).into()
			);
		}
		// What the app needs, and all that was there before, because the new token takes the place
		// of the old one.
		let before = self.find( asked.member.id , &asked.service )?;
		let mut wants = before.map( |one| one.can ).unwrap_or_default();
		if let Some( app ) = &asked.app {
			let mut used = self.used_in( &app.lambdas );
			wants.extend( used.remove( &asked.service ).map( |used| used.wants ).unwrap_or_default() );
		}
		if wants.is_empty() {
			let message = "Nothing says what it is for. Connect it from an app.";
			return Err( Failure::bad_input( "app" , message ).into() );
		}
		let ( state , verifier ) = ( going::new_secret() , going::new_secret() );
		let back = format!( "{}{BACK}" , self.settings.address );
		let address = going::address_of( sign_in , &back , &state , &verifier , &wants );
		let now = self.people.time();
		let started = Started {
			session: call.signed_in()?.session ,
			account: asked.member.id ,
			app: asked.app.map( |app| app.id ) ,
			service: asked.service ,
			wants ,
			verifier: Hidden::new( verifier ) ,
			view: view.to_owned() ,
			until: now + LASTS ,
		};
		let mut all = lock( &self.started );
		all.retain( |_ , one| one.until > now );
		// Whoever begins again has left the one before.
		all.retain( |_ , one| one.session != started.session || one.service != started.service );
		if all.len() >= MOST_STARTED {
			return Err( Failure::too_many_requests( std::time::Duration::from_secs( 60 ) ).into() );
		}
		all.insert( state , started );
		Ok( Json::object( [ ( "address" , address.into() ) ] ) )
	}

	/// Whether an address leads to this host: a path at its own, or anything at that of an app.
	fn is_here( &self , view: &str ) -> bool {
		if view.bytes().any( |byte| !byte.is_ascii_graphic() || byte == b'\\' ) {
			return false;
		}
		if view.starts_with( '/' ) {
			return !view.starts_with( "//" );
		}
		let rest = view.strip_prefix( "https://" ).or_else( || view.strip_prefix( "http://" ) );
		let start = rest.and_then( |rest| rest.find( '/' ).map( |at| view.len() - rest.len() + at ) );
		start.is_some_and( |start| {
			view[ ..start ] == self.settings.address || self.apps.site_at( &view[ ..start ] ).is_some()
		})
	}

	/// Takes what the browser brings back from a service.
	pub( super ) fn finish( &self , call: &Call , input: &Input ) -> Result<Json> {
		let signed_in = call.signed_in()?;
		let state = input.text( "state" )?;
		let now = self.people.time();
		let none = || Failure::not_found( "Nothing waits for this. Connect it again." );
		let started = {
			let mut all = lock( &self.started );
			// One of somebody else stays, or anybody could end it.
			let is_own = all.get( state ).is_some_and( |one| one.session == signed_in.session );
			let own = if is_own { all.remove( state ) } else { None };
			own.filter( |one| one.until > now ).ok_or_else( none )?
		};
		let mut members = self.people.accounts_of( signed_in.person )?.into_iter();
		if !members.any( |one| one.id == started.account ) {
			return Err( none().into() );
		}
		let service = self.service( &started.service )?;
		let answer = |is_connected: bool , missing: Vec<String>| {
			Json::object( [
				( "view" , started.view.as_str().into() ) ,
				( "name" , service.title.as_str().into() ) ,
				( "is_connected" , is_connected.into() ) ,
				( "missing" , missing.into() ) ,
			])
		};
		// They said no there.
		let Some( code ) = input.optional_text( "code" )? else {
			return Ok( answer( false , Vec::new() ) );
		};
		let ServiceKind::SignIn( sign_in ) = &service.kind else { return Err( none().into() ) };
		call.seat.leave();
		let back = format!( "{}{BACK}" , self.settings.address );
		let given = going::ask(
			sign_in ,
			&[
				( "grant_type" , "authorization_code" ) ,
				( "code" , code ) ,
				( "redirect_uri" , &back ) ,
				( "code_verifier" , started.verifier.reveal() ) ,
			] ,
		);
		let given = given.map_err( |_| Failure::service_failed( &started.service ) )?;
		// Without a word about it, it is all that was asked for.
		let can = given.can.clone().unwrap_or_else( || started.wants.clone() );
		let missing = started.wants.difference( &can ).cloned().collect();
		let place = place_of( started.account , &started.service );
		self.people.database().update( |tx| {
			let before = tx.get::<Connected>( CONNECTED , &place )?.unwrap_or_default();
			let mut apps = before.apps;
			apps.extend( started.app );
			let one = Connected {
				at: now ,
				apps ,
				can ,
				renews: given.renews.clone() ,
				token: Some( given.token( now ) ) ,
				..Connected::default()
			};
			tx.put( CONNECTED , &place , &one )
		})?;
		Ok( answer( true , missing ) )
	}

	/// Keeps the key that somebody has at a service.
	pub( super ) fn save_key( &self , call: &Call , input: &Input ) -> Result<Json> {
		let asked = self.asked_by( call , input )?;
		let ServiceKind::Key( service ) = &self.service( &asked.service )?.kind else {
			return Err( Failure::not_supported( "People sign in at this service." ).into() );
		};
		let wrong = || Failure::bad_input( "values" , "Every field needs a text." );
		let mut keys = BTreeMap::new();
		for ( field , value ) in input.object( "values" )? {
			let Json::Text( value ) = value else { return Err( wrong().into() ) };
			let value = value.trim();
			if value.is_empty() || value.len() > LONGEST_KEY || value.contains( char::is_control )
			{
				return Err( wrong().into() );
			}
			keys.insert( field.clone() , Hidden::new( value.to_owned() ) );
		}
		if !has_all( &service.fields , &keys ) {
			return Err( wrong().into() );
		}
		let a_day = input.optional_number( "a_day" )?.filter( |most| *most > 0 );
		let ( place , now ) = ( place_of( asked.member.id , &asked.service ) , self.people.time() );
		self.people.database().update( |tx| {
			let mut one = tx.get::<Connected>( CONNECTED , &place )?.unwrap_or_default();
			one.apps.extend( asked.app.as_ref().map( |app| app.id ) );
			( one.at , one.keys , one.a_day ) = ( now , keys.clone() , a_day );
			tx.put( CONNECTED , &place , &one )
		})?;
		Ok( Json::Null )
	}

	/// Forgets a service, or only takes it from one app.
	pub( super ) fn remove( &self , call: &Call , input: &Input ) -> Result<Json> {
		let asked = self.asked_by( call , input )?;
		if let Some( app ) = &asked.app {
			self.change( &asked , |one| {
				one.apps.remove( &app.id );
			})?;
			return Ok( Json::Null );
		}
		let place = place_of( asked.member.id , &asked.service );
		let found = self.people.database().update( |tx| {
			let found = tx.get::<Connected>( CONNECTED , &place )?;
			tx.delete( CONNECTED , &place )?;
			Ok( found )
		})?;
		let kind = self.settings.services.get( &asked.service ).map( |one| &one.kind );
		if let ( Some( found ) , Some( ServiceKind::SignIn( sign_in ) ) ) = ( found , kind ) {
			call.seat.leave();
			let access = found.token.as_ref().map( |token| token.access.reveal() );
			if let Some( token ) = found.renews.as_ref().map( Hidden::reveal ).or( access ) {
				going::revoke( sign_in , token );
			}
		}
		Ok( Json::Null )
	}

	/// Everything of whoever is signed in, and what each service could be used for.
	pub( super ) fn list_own( &self , call: &Call , _: &Input ) -> Result<Json> {
		let mut items = Vec::new();
		for member in self.people.accounts_of( call.signed_in()?.person )? {
			let Some( instance ) = self.people.instance( member.instance ) else { continue };
			let apps = self.apps.reached_by( &member )?;
			let used: Vec<_> = apps.iter().map( |app| self.used_in( &app.lambdas ) ).collect();
			for ( name , service ) in &self.settings.services {
				let own = self.find( member.id , name )?;
				let allowed = own.as_ref().map( |own| own.apps.clone() ).unwrap_or_default();
				let apps = apps.iter().zip( &used ).filter_map( |( app , used )| {
					let used = used.get( name )?;
					let hosts: BTreeSet<_> =
						service.hosts.names().chain( used.hosts.iter().cloned() ).collect();
					Some( Json::object( [
						( "id" , app.id.into() ) ,
						( "name" , app.name.as_str().into() ) ,
						( "wants" , used.wants.iter().cloned().collect::<Vec<_>>().into() ) ,
						( "hosts" , hosts.into_iter().collect::<Vec<_>>().into() ) ,
						( "is_allowed" , allowed.contains( &app.id ).into() ) ,
					]))
				});
				let apps = Json::List( apps.collect() );
				let ( kind , fields , get_it_at ) = match &service.kind {
					ServiceKind::SignIn( _ ) => ( "sign_in" , Vec::new() , None ) ,
					ServiceKind::Key( key ) => {
						( "key" , key.fields.clone() , key.get_it_at.clone() )
					}
				};
				let fields = fields.into_iter().map( |( field , title )| {
					Json::object( [ ( "field" , field.into() ) , ( "name" , title.into() ) ] )
				});
				let shown = own
					.as_ref()
					.map( |own| ( own.at , own.can.clone() , own.is_broken , own.a_day ) );
				let level = self.level_of( name , service , &instance , own );
				items.push( Json::object( [
					( "service" , name.as_str().into() ) ,
					( "name" , service.title.as_str().into() ) ,
					( "kind" , kind.into() ) ,
					( "account" , member.id.into() ) ,
					( "account_name" , member.name.as_str().into() ) ,
					( "instance" , instance.name().into() ) ,
					( "apps" , apps ) ,
					( "at" , shown.as_ref().map( |one| one.0 ).into() ) ,
					(
						"can" ,
						shown.as_ref()
							.map( |one| one.1.iter().cloned().collect::<Vec<_>>() )
							.into() ,
					) ,
					( "is_broken" , shown.as_ref().is_some_and( |one| one.2 ).into() ) ,
					( "a_day" , shown.as_ref().and_then( |one| one.3 ).into() ) ,
					( "level" , level.as_ref().map( name_of ).into() ) ,
					( "fields" , Json::List( fields.collect() ) ) ,
					( "get_it_at" , get_it_at.into() ) ,
				]));
			}
		}
		let back = format!( "{}{BACK}" , self.settings.address );
		Ok( Json::object( [ ( "items" , Json::List( items ) ) , ( "back" , back.into() ) ] ) )
	}

	/// As if ten minutes went by for all who are at a service.
	#[ cfg( test ) ]
	pub( crate ) fn end_all( &self ) {
		let now = self.people.time();
		lock( &self.started ).values_mut().for_each( |one| one.until = now );
	}
}
