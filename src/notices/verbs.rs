//! What the shell asks for: the list, the choices, and this browser.

use std::sync::Arc;
use std::time::Instant;

use anyhow::Result;
use jiff::Timestamp;
use jiff::civil::Time;
use jiff::tz::TimeZone;

use super::choices::{ Lowest , OF_HOST , Quiet };
use super::{
	IPB , LOOKS_FOR , Notice , Notices , PUSHOVER , PushDevice , Way , all_of , carry , choices_of , count ,
	devices_of , has_sender , leave , lock , place_of , targets_of , unread_of ,
};
use crate::encryption::{ PushTo , Uuid };
use crate::json::{ Json , Object };
use crate::store::{ NOTICE_CHOICES , NOTICES , PUSH_DEVICES , Tx };
use crate::wire::{ Call , Failure , Input , Kind , Registry , Verb };

/// How many the list shows at once.
const PAGE: u64 = 50;
/// How long the key of a person at Pushover or iPB can be.
const LONGEST_KEY: usize = 200;

fn read_id( input: &Input , name: &str ) -> Result<Uuid , Failure> {
	let wrong = |_| Failure::bad_input( name , &format!( "{name} must be a UUID in lowercase." ) );
	input.text( name )?.parse().map_err( wrong )
}

fn read_time( input: &Object , name: &str ) -> Result<Time , Failure> {
	let wrong = || Failure::bad_input( "quiet" , &format!( "{name} must be a time such as 22:00." ) );
	let Some( Json::Text( text ) ) = input.get( name ) else { return Err( wrong() ) };
	Time::strptime( "%H:%M" , text ).map_err( |_| wrong() )
}

impl Notices {
	/// Adds the verbs of this module.
	pub fn register( self: &Arc<Self> , registry: &mut Registry ) {
		const APPS: &[ Kind ] = &[ Kind::Page , Kind::Lambda ];
		const SHELL: &[ Kind ] = &[ Kind::Session ];
		type Run = fn( &Notices , &Call , &Input ) -> Result<Json>;
		let verbs: [ ( _ , _ , _ , Run ); 10 ] = [
			( "notices.send" , APPS , true , Notices::send ) ,
			( "notices.list" , SHELL , false , Notices::list ) ,
			( "notices.count" , SHELL , false , Notices::count_unread ) ,
			( "notices.read" , SHELL , true , Notices::read ) ,
			( "notices.open" , SHELL , true , Notices::open ) ,
			( "notices.choices" , SHELL , false , Notices::show_choices ) ,
			( "notices.choose" , SHELL , true , Notices::choose ) ,
			( "notices.test" , SHELL , true , Notices::test ) ,
			( "devices.push" , SHELL , true , Notices::add_device ) ,
			( "devices.stop_push" , SHELL , true , Notices::stop_device ) ,
		];
		for ( name , callers , changes , run ) in verbs {
			let notices = Arc::clone( self );
			let verb = Verb { name , callers , changes , before_setup: false };
			registry.add( verb , move |call , input| run( &notices , call , input ) );
		}
	}

	/// At the address of an app there are only those of that app.
	fn is_shown_at( call: &Call , notice: &Notice ) -> bool {
		call.site.app.is_none() || call.site.app == notice.app
	}

	fn show( &self , id: Uuid , notice: &Notice ) -> Json {
		let ( title , text ) = self.words( notice );
		let instance =
			notice.account.and_then( |account| self.parts.people.member_in( account ).ok() );
		let instance = instance.and_then( |member| self.parts.people.instance( member.instance ) );
		Json::object( [
			( "id" , id.into() ) ,
			( "app" , notice.app.into() ) ,
			( "instance" , instance.map( |one| one.name() ).into() ) ,
			( "title" , title.into() ) ,
			( "text" , text.into() ) ,
			( "urgency" , notice.urgency.as_str().into() ) ,
			( "at" , notice.at.into() ) ,
			( "is_read" , notice.read.into() ) ,
		])
	}

	fn list( &self , call: &Call , input: &Input ) -> Result<Json> {
		let person = call.signed_in()?.person;
		let before = input.value( "before" ).map( |_| read_id( input , "before" ) ).transpose()?;
		let most = input.optional_number( "limit" )?.unwrap_or( PAGE ).clamp( 1 , PAGE );
		let most = usize::try_from( most )?;
		let mut all = self.database().view( |tx| all_of( tx , person ) )?;
		all.retain( |( id , one )| {
			Self::is_shown_at( call , one ) && before.is_none_or( |before| *id < before )
		});
		all.reverse();
		let has_more = all.len() > most;
		all.truncate( most );
		let next = all.last().filter( |_| has_more ).map( |( id , _ )| *id );
		let items = all.iter().map( |( id , one )| self.show( *id , one ) ).collect();
		Ok( Json::object( [ ( "items" , Json::List( items ) ) , ( "next" , next.into() ) ] ) )
	}

	fn unread_at( call: &Call , tx: &Tx , person: Uuid ) -> Result<u64> {
		let Some( app ) = call.site.app else { return unread_of( tx , person ) };
		let own = all_of( tx , person )?;
		Ok( u64::try_from(
			own.iter().filter( |( _ , one )| !one.read && one.app == Some( app ) ).count() ,
		)? )
	}

	/// How many are unread. The shell asks again and again, and says which app is in front.
	fn count_unread( &self , call: &Call , input: &Input ) -> Result<Json> {
		let person = call.signed_in()?.person;
		if input.value( "app" ).is_some() {
			let app = read_id( input , "app" )?;
			// Whatever is in there is of an app that exists, so that it cannot grow.
			if self.parts.apps.name_of( app ).is_some() {
				let mut looking = lock( &self.looking );
				if input.flag( "looks" )? {
					looking.insert( ( person , app ) , Instant::now() + LOOKS_FOR );
				} else {
					looking.remove( &( person , app ) );
				}
			}
		}
		let [ notes , maintenance ] = self.parts.people.notes_for( person )?;
		self.database().view( |tx| {
			let choices = choices_of( tx , person )?;
			// They are asked once, when an app has something for them and nothing brings it.
			let asks = !choices.was_asked
				&& self.is_on( "device" )
				&& !has_sender( tx , person )?
				&& all_of( tx , person )?.iter().any( |( _ , one )| one.app.is_some() );
			Ok( Json::object( [
				( "unread" , Self::unread_at( call , tx , person )?.into() ) ,
				( "asks" , asks.into() ) ,
				notes ,
				maintenance ,
				( "tells_names" , choices.tells_names.into() ) ,
			]))
		})
	}

	/// Marks some as read, or all, here and on every other device.
	fn read( &self , call: &Call , input: &Input ) -> Result<Json> {
		let person = call.signed_in()?.person;
		let ids = input.optional_texts( "ids" )?;
		if ids.is_none() && !input.flag( "all" )? {
			return Err( Failure::bad_input( "ids" , "ids or all is missing." ).into() );
		}
		self.database().update( |tx| {
			let mut done = 0;
			for ( id , mut one ) in all_of( tx , person )? {
				let is_meant = ids.as_ref().is_none_or( |ids| ids.contains( &id.to_string() ) );
				if one.read || !is_meant || !Self::is_shown_at( call , &one ) {
					continue;
				}
				one.read = true;
				tx.put( NOTICES , &place_of( person , id ) , &one )?;
				done += 1;
			}
			count( tx , person , -done )?;
			Ok( Json::object( [ ( "unread" , Self::unread_at( call , tx , person )?.into() ) ] ) )
		})
	}

	/// Says where one leads to, and marks it as read.
	fn open( &self , call: &Call , input: &Input ) -> Result<Json> {
		let person = call.signed_in()?.person;
		let id = read_id( input , "id" )?;
		let gone = || Failure::not_found( "This notification is not there any more." );
		let found = self.database().update( |tx| {
			let place = place_of( person , id );
			let found: Option<Notice> = tx.get( NOTICES , &place )?;
			let Some( mut one ) = found.filter( |one| Self::is_shown_at( call , one ) ) else {
				return Ok( None );
			};
			if !one.read {
				one.read = true;
				tx.put( NOTICES , &place , &one )?;
				count( tx , person , -1 )?;
			}
			Ok( Some( one ) )
		})?;
		let one = found.ok_or_else( gone )?;
		let Some( app ) = one.app else {
			return Ok( Json::object( [ ( "path" , one.link.into() ) ] ) );
		};
		let account = one.account.ok_or_else( gone )?;
		if !self.may_see( app , account )? {
			return Err( gone().into() );
		}
		let instance = self.parts.people.member_in( account )?.instance;
		let is_at_app = call.site.app.is_some();
		let start = self.parts.apps.start_in( app , instance , is_at_app ).ok_or_else( gone )?;
		let path = Some( start + &one.link ).filter( |path| !path.is_empty() );
		Ok( Json::object( [
			( "path" , path.unwrap_or_else( || "/".to_owned() ).into() ) ,
			( "account" , account.into() ) ,
			( "app" , app.into() ) ,
		]))
	}

	fn show_choices( &self , call: &Call , _: &Input ) -> Result<Json> {
		let signed_in = call.signed_in()?;
		let person = signed_in.person;
		let own_apps = self.parts.apps.apps_of( person )?;
		self.database().view( |tx| {
			let choices = choices_of( tx , person )?;
			let browser = self.parts.people.browser_of( tx , signed_in.session )?;
			let mut senders = Vec::new();
			let mut devices = Vec::new();
			for ( session , one ) in devices_of( tx , person )? {
				let name = self.parts.people.browser_of( tx , session )?.and_then( |one| one.name );
				let app = one.app.and_then( |app| self.parts.apps.name_of( app ) );
				senders.push( session.to_string() );
				devices.push( Json::object( [
					( "id" , session.into() ) ,
					( "name" , name.into() ) ,
					( "app" , app.into() ) ,
					( "is_this" , ( session == signed_in.session ).into() ) ,
				]));
			}
			let services =
				[ PUSHOVER , IPB ].into_iter().filter( |name| self.is_on( name ) ).map( |name| {
					let is_set = !choices.key_of( name ).is_empty();
					if is_set {
						senders.push( name.to_owned() );
					}
					Json::object( [ ( "kind" , name.into() ) , ( "is_set" , is_set.into() ) ] )
				});
			let services = services.collect();
			let lowest = |app: Option<Uuid>| {
				let all = senders
					.iter()
					.map( |one| ( one.clone() , choices.lowest_of( app , one ).as_str().into() ) );
				Json::Object( all.collect() )
			};
			let apps = own_apps.iter().map( |( id , name )| {
				Json::object( [
					( "id" , ( *id ).into() ) ,
					( "name" , name.as_str().into() ) ,
					( "lowest" , lowest( Some( *id ) ) ) ,
				])
			});
			let quiet = choices.quiet.as_ref().map( |quiet| {
				Json::object( [
					( "from" , quiet.from.strftime( "%H:%M" ).to_string().into() ) ,
					( "to" , quiet.to.strftime( "%H:%M" ).to_string().into() ) ,
					( "zone" , quiet.zone.as_str().into() ) ,
				])
			});
			Ok( Json::object( [
				// A browser that others use too shows nothing of anybody.
				(
					"can_push" ,
					( self.is_on( "device" ) && browser.is_some_and( |one| !one.is_shared ) ).into() ,
				) ,
				( "push_key" , self.key.public().into() ) ,
				( "devices" , Json::List( devices ) ) ,
				( "services" , Json::List( services ) ) ,
				( "apps" , Json::List( apps.collect() ) ) ,
				( "host" , lowest( None ) ) ,
				( "quiet" , quiet.into() ) ,
				( "also_looking" , choices.also_looking.into() ) ,
				( "tells_names" , choices.tells_names.into() ) ,
			]))
		})
	}

	/// Changes what is given, and leaves the rest.
	fn choose( &self , call: &Call , input: &Input ) -> Result<Json> {
		let person = call.signed_in()?.person;
		self.database().update( |tx| {
			let mut choices = choices_of( tx , person )?;
			for ( name , flag ) in [
				( "also_looking" , &mut choices.also_looking ) ,
				( "tells_names" , &mut choices.tells_names ) ,
				( "was_asked" , &mut choices.was_asked ) ,
			] {
				if input.value( name ).is_some() {
					*flag = input.flag( name )?;
				}
			}
			for ( name , key ) in [ ( PUSHOVER , &mut choices.pushover ) , ( IPB , &mut choices.ipb ) ] {
				let Some( given ) = input.optional_text( name )? else { continue };
				let given = given.trim();
				let good = |byte: u8| byte.is_ascii_alphanumeric() || b"-_.".contains( &byte );
				if given.len() > LONGEST_KEY || !given.bytes().all( good ) {
					let message = "This is not a key as the service gives it.";
					return Err( Failure::bad_input( name , message ).into() );
				}
				given.clone_into( key );
			}
			match input.value( "quiet" ) {
				None => {}
				Some( Json::Bool( false ) ) => choices.quiet = None ,
				Some( Json::Object( quiet ) ) => {
					let zone = match quiet.get( "zone" ) {
						Some( Json::Text( zone ) ) if TimeZone::get( zone ).is_ok() => zone.clone() ,
						_ => {
							let message = "zone must be a time zone such as Europe/Berlin.";
							return Err( Failure::bad_input( "quiet" , message ).into() );
						}
					};
					let ( from , to ) = ( read_time( quiet , "from" )? , read_time( quiet , "to" )? );
					choices.quiet = Some( Quiet { from , to , zone } );
				}
				Some( _ ) => {
					let message = "quiet must be false, or an object with from, to and zone.";
					return Err( Failure::bad_input( "quiet" , message ).into() );
				}
			}
			if let Some( sender ) = input.optional_text( "sender" )? {
				let lowest = Lowest::read( input.text( "lowest" )? )?;
				let of = match input.text( "of" )? {
					OF_HOST => None ,
					_ => Some( read_id( input , "of" )? ) ,
				};
				if of.is_some_and( |app| self.parts.apps.name_of( app ).is_none() ) {
					return Err( Failure::not_found( "There is no such app." ).into() );
				}
				let own = targets_of( tx , person , None , &choices )?;
				let is_device =
					devices_of( tx , person )?.iter().any( |( id , _ )| id.to_string() == sender );
				if !is_device && !own.iter().any( |one| one.id() == sender ) {
					return Err( Failure::not_found( "There is no such sender." ).into() );
				}
				let of = of.map_or_else( || OF_HOST.to_owned() , |app| app.to_string() );
				choices.lowest.entry( of ).or_default().insert( sender.to_owned() , lowest );
			}
			tx.put( NOTICE_CHOICES , person.as_bytes() , &choices )
		})?;
		Ok( Json::object( [] ) )
	}

	/// Sends one to everything that the person has set up.
	fn test( &self , call: &Call , _: &Input ) -> Result<Json> {
		let person = call.signed_in()?.person;
		let now = Timestamp::now();
		let notice = Notice {
			app: call.site.app ,
			..Notice::of_host( "told.test" , &[] , "/" , now ).tagged( "test".to_owned() )
		};
		let notice = Notice { account: None , ..notice };
		let goes_to =
			self.database().update( |tx| leave( tx , person , &notice.urgent() , Way::default() ) )?;
		self.wake();
		Ok( Json::object( [ ( "senders" , goes_to.into_iter().collect::<Vec<_>>().into() ) ] ) )
	}

	/// Lets this browser show notifications.
	fn add_device( &self , call: &Call , input: &Input ) -> Result<Json> {
		let signed_in = call.signed_in()?;
		if !self.is_on( "device" ) {
			return Err( Failure::not_supported( "This host sends nothing to devices." ).into() );
		}
		let endpoint = input.text( "endpoint" )?;
		if carry::host_of( endpoint ).is_none() {
			let message = "The host does not know the push service of this browser.";
			return Err( Failure::bad_input( "endpoint" , message ).into() );
		}
		let ( public , auth ) = ( input.text( "public" )? , input.text( "auth" )? );
		if PushTo::read( public , auth ).is_err() {
			let message = "These are not the keys of a browser.";
			return Err( Failure::bad_input( "public" , message ).into() );
		}
		self.database().update( |tx| {
			let browser = self.parts.people.browser_of( tx , signed_in.session )?;
			let browser = browser.ok_or_else( Failure::not_signed_in )?;
			if browser.is_shared {
				let message = "Others use this browser too, so it shows no notifications.";
				return Err( Failure::not_allowed( message ).into() );
			}
			// The same browser can have had another session, or another person.
			for ( place , one ) in tx.all::<PushDevice>( PUSH_DEVICES )? {
				if one.endpoint == endpoint {
					tx.delete( PUSH_DEVICES , &place )?;
				}
			}
			let device = PushDevice {
				person: signed_in.person ,
				app: call.site.app ,
				parent: browser.parent ,
				endpoint: endpoint.to_owned() ,
				public: public.to_owned() ,
				auth: auth.to_owned() ,
				made: Timestamp::now() ,
			};
			tx.put( PUSH_DEVICES , signed_in.session.as_bytes() , &device )
		})?;
		Ok( Json::object( [] ) )
	}

	fn stop_device( &self , call: &Call , _: &Input ) -> Result<Json> {
		let session = call.signed_in()?.session;
		self.database().update( |tx| tx.delete( PUSH_DEVICES , session.as_bytes() ) )?;
		Ok( Json::object( [] ) )
	}
}
