//! Asking for access. Whoever asks always gets the same answer after the same time, whether or not
//! anything is there. Only afterwards the host looks what the address means, and for whom that is.

use std::collections::BTreeSet;
use std::sync::mpsc::{ RecvTimeoutError , SyncSender , sync_channel };
use std::sync::{ Arc , Weak };
use std::thread;
use std::time::{ Duration , Instant };

use anyhow::Result;
use jiff::{ SignedDuration , Timestamp };
use serde::{ Deserialize , Serialize };

use crate::apps::{ Apps , Target };
use crate::docs::{ Kept , what_keeps , who_can_share };
use crate::encryption::Uuid;
use crate::json::Json;
use crate::log;
use crate::log::caught;
use crate::notices::{ Notice , Way , leave };
use crate::owner::read_id;
use crate::people::{ Instance , Member , People , Rank };
use crate::store::{ ASKS , Tx , WriteTx };
use crate::wire::{ Call , Failure , Input , Kind , Registry , Verb };

/// What goes into the activity log.
pub( crate ) const NOTED: [ &str; 1 ] = [ "asking.let_in" ];

/// After this long there is an answer, whatever the host has done until then.
const ANSWER: Duration = Duration::from_millis( 300 );
/// How often it looks whether somebody can open now what they asked for.
const EVERY: Duration = Duration::from_secs( 10 );
/// How long a message and an address can be.
const LONGEST: usize = 500;
const LONGEST_LINK: usize = 2000;
const A_DAY: SignedDuration = SignedDuration::from_hours( 24 );
/// How long one waits for somebody.
const KEPT: SignedDuration = SignedDuration::from_hours( 30 * 24 );

#[ derive( Clone , Debug , Serialize , Deserialize ) ]
struct Ask {
	person: Uuid ,
	link: String ,
	message: String ,
	at: Timestamp ,
	state: State ,
}

#[ derive( Clone , Debug , Serialize , Deserialize ) ]
enum State {
	/// Nobody has looked yet what it is about.
	New ,
	Open( About ) ,
	/// It is only here so that the next one on the same day is not another.
	Over ,
}

/// What an address leads to.
#[ derive( Clone , Debug , PartialEq , Eq , Serialize , Deserialize ) ]
struct About {
	instance: Uuid ,
	app: Uuid ,
	/// For a doc in an app that the person can open, the accounts that can share it.
	#[ serde( default , skip_serializing_if = "Option::is_none" ) ]
	doc: Option<Doc> ,
}

#[ derive( Clone , Debug , PartialEq , Eq , Serialize , Deserialize ) ]
struct Doc {
	collection: String ,
	id: String ,
	sharers: BTreeSet<Uuid> ,
}

/// How it is now for whoever asked.
enum Now {
	Nothing ,
	Opens ,
	Shut( About ) ,
}

pub struct Asking {
	people: Arc<People> ,
	apps: Arc<Apps> ,
	/// How many addresses somebody can ask for in a day.
	a_day: usize ,
}

fn all_asks( tx: &Tx ) -> Result<Vec<( Uuid , Ask )>> {
	let all = tx.all::<Ask>( ASKS )?.into_iter();
	all.map( |( place , ask )| Ok( ( Uuid::from_slice( &place )? , ask ) ) ).collect()
}

/// Forgets what a person asked for.
pub( crate ) fn forget_person( tx: &WriteTx , person: Uuid ) -> Result<()> {
	for ( id , ask ) in all_asks( tx )? {
		if ask.person == person {
			tx.delete( ASKS , &id.0 )?;
		}
	}
	Ok( () )
}

impl Asking {
	#[ must_use ]
	pub fn new( people: Arc<People> , apps: Arc<Apps> , a_day: usize ) -> Arc<Self> {
		Arc::new( Self { people , apps , a_day } )
	}

	/// Adds the verbs of this module.
	pub fn register( self: &Arc<Self> , registry: &mut Registry ) {
		type Run = fn( &Asking , &Call , &Input ) -> Result<Json>;
		let verbs: [ ( _ , _ , Run ); 4 ] = [
			( "asking.ask" , true , Self::ask ) ,
			( "asking.drop" , true , Self::drop ) ,
			( "asking.let_in" , true , Self::let_in ) ,
			( "asking.list" , false , Self::list ) ,
		];
		for ( name , changes , run ) in verbs {
			let asking = Arc::clone( self );
			let verb = Verb { name , callers: &[ Kind::Session ] , changes , before_setup: false };
			registry.add( verb , move |call , input| run( &asking , call , input ) );
		}
	}

	/// Looks from now on, until what this gives is dropped.
	///
	/// # Errors
	///
	/// If there can be no thread.
	pub fn start(
		self: &Arc<Self> ,
		is_open: impl Fn() -> bool + Send + 'static ,
	) -> Result<SyncSender<()>> {
		let ( going , gone ) = sync_channel( 0 );
		let weak: Weak<Self> = Arc::downgrade( self );
		thread::Builder::new().name( "asking".to_owned() ).spawn( move || {
			while gone.recv_timeout( EVERY ) == Err( RecvTimeoutError::Timeout ) {
				let Some( asking ) = weak.upgrade() else { return };
				if is_open()
					&& let Err( error ) = caught( || asking.look( Timestamp::now() ) )
				{
					log!( "[error] who asks for access: {error:#}" );
				}
			}
		})?;
		Ok( going )
	}

	fn ask( &self , call: &Call , input: &Input ) -> Result<Json> {
		let started = Instant::now();
		let person = call.signed_in()?.person;
		let link = input.text( "link" )?.trim().to_owned();
		if link.is_empty() || link.len() > LONGEST_LINK {
			return Err( Failure::bad_input( "link" , "link must be an address." ).into() );
		}
		let message = input.optional_text( "message" )?.unwrap_or_default().trim().to_owned();
		if message.chars().count() > LONGEST {
			let problem = format!( "A message can have {LONGEST} characters." );
			return Err( Failure::bad_input( "message" , &problem ).into() );
		}
		let now = Timestamp::now();
		self.people.database().update( |tx| {
			let all = all_asks( tx )?;
			let mut own = all.iter().filter( |( _ , ask )| {
				ask.person == person && now.duration_since( ask.at ).abs() < A_DAY
			});
			if own.clone().count() < self.a_day && !own.any( |( _ , ask )| ask.link == link ) {
				let ask = Ask { person , link , message , at: now , state: State::New };
				tx.put( ASKS , &Uuid::random().0 , &ask )?;
			}
			Ok( () )
		})?;
		thread::sleep( ANSWER.saturating_sub( started.elapsed() ) );
		Ok( Json::Null )
	}

	/// What an address means for somebody now.
	fn understand( &self , person: Uuid , link: &str ) -> Result<Now> {
		let own = self.people.accounts_of( person )?;
		let found = self.people.instances().into_iter().filter( |one| !one.is_test );
		let mut found: Vec<( Arc<Instance> , Target )> = found
			.filter_map( |one| {
				let target = self.apps.target_of( link , &one )?;
				Some( ( one , target ) )
			})
			.collect();
		let is_own = |one: &Instance| own.iter().any( |account| account.instance == one.id );
		// A link without the name of an instance is for the first one of the app.
		let place = |( one , target ): &( Arc<Instance> , Target )| {
			( !is_own( one ) , self.apps.place_in( target.app , one.id ) )
		};
		found.sort_by_key( place );
		let Some( ( instance , target ) ) = found.into_iter().next() else { return Ok( Now::Nothing ) };
		let about = About { instance: instance.id , app: target.app , doc: None };
		let account = own.iter().find( |account| account.instance == instance.id );
		let Some( account ) = account.filter( |account| !account.is_over ) else {
			return Ok( Now::Shut( about ) );
		};
		if !self.people.may_open( account , target.app )? {
			return Ok( Now::Shut( about ) );
		}
		for id in &target.parts {
			for name in &target.collections {
				let Some( collection ) = instance.collections.find( name ) else { continue };
				let Some( ( _ , kept ) ) = what_keeps( &instance , &collection , id , account.id )?
				else {
					continue;
				};
				return Ok( match kept {
					None | Some( Kept::NoKey ) => Now::Opens ,
					Some( Kept::InTrash ) => Now::Nothing ,
					Some( Kept::NotShared | Kept::ShareEnded ) => {
						let sharers = who_can_share( &instance , &collection , id )?;
						let ( collection , id ) = ( name.clone() , id.clone() );
						Now::Shut( About {
							doc: Some( Doc { collection , id , sharers } ) ,
							..about
						})
					}
				});
			}
		}
		Ok( Now::Opens )
	}

	/// Looks what each one is about, and who has been let in since.
	pub( crate ) fn look( &self , now: Timestamp ) -> Result<()> {
		for ( id , ask ) in self.people.database().view( all_asks )? {
			let age = now.duration_since( ask.at );
			let is_new = matches!( ask.state , State::New );
			if matches!( ask.state , State::Over ) || age > KEPT {
				if age > A_DAY {
					self.people.database().update( |tx| tx.delete( ASKS , &id.0 ) )?;
				}
				continue;
			}
			let state = match self.understand( ask.person , &ask.link )? {
				Now::Shut( about ) => {
					if is_new {
						self.tell_those_who_can( &ask , &about )?;
					}
					State::Open( about )
				}
				// Nobody hears of a new one that leads nowhere, or that opens anyway.
				Now::Nothing if !is_new => continue ,
				Now::Nothing => State::Over ,
				Now::Opens => {
					if !is_new {
						self.tell_who_asked( &ask )?;
					}
					State::Over
				}
			};
			self.people.database().update( |tx| {
				// Somebody can have closed it meanwhile.
				match tx.get::<Ask>( ASKS , &id.0 )? {
					Some( Ask { state: State::New | State::Open( _ ) , .. } ) => {
						tx.put( ASKS , &id.0 , &Ask { state , ..ask.clone() } )
					}
					_ => Ok( () ) ,
				}
			})?;
		}
		Ok( () )
	}

	fn tell_those_who_can( &self , ask: &Ask , about: &About ) -> Result<()> {
		let name = self.people.name_of( ask.person )?;
		let app = self.apps.name_of( about.app ).unwrap_or_default();
		let kind = if about.doc.is_some() { "told.asks_doc" } else { "told.asks" };
		self.people.database().update( |tx| {
			let to = if let Some( doc ) = &about.doc {
				let mut to = BTreeSet::new();
				for account in &doc.sharers {
					to.extend( self.people.who_hears( tx , *account )? );
				}
				to
			} else {
				self.people.who_manages( tx , about.instance , Rank::Admin )?
			};
			for person in to {
				if person != ask.person {
					let names =
						[ ( "name" , name.as_str() ) , ( "app" , &app ) , ( "message" , &ask.message ) ];
					let notice = Notice::of_host( kind , &names , "/_host/attention" , ask.at );
					leave( tx , person , &notice , Way::default() )?;
				}
			}
			Ok( () )
		})
	}

	fn tell_who_asked( &self , ask: &Ask ) -> Result<()> {
		// A notification leads to a place of the host. An app's own address stays as it is.
		let link = ask.link.strip_prefix( self.people.address() ).unwrap_or( &ask.link );
		let notice = Notice::of_host( "told.let_in" , &[] , link , Timestamp::now() );
		self.people
			.database()
			.update( |tx| leave( tx , ask.person , &notice , Way::default() ).map( drop ) )
	}

	/// The one with this ID, if the caller can do something about it.
	fn find( &self , call: &Call , id: Uuid ) -> Result<( Ask , About )> {
		let gone = || Failure::not_found( "Nobody asks for that any more." );
		let ask: Ask = self.people.database().view( |tx| tx.get( ASKS , &id.0 ) )?.ok_or_else( gone )?;
		let State::Open( about ) = ask.state.clone() else { return Err( gone().into() ) };
		if self.is_for( call , &about )? { Ok( ( ask , about ) ) } else { Err( gone().into() ) }
	}

	fn is_for( &self , call: &Call , about: &About ) -> Result<bool> {
		match &about.doc {
			Some( doc ) => {
				let own = self.people.accounts_of( call.signed_in()?.person )?;
				Ok( own
					.iter()
					.any( |account| !account.is_over && doc.sharers.contains( &account.id ) ) )
			}
			None => {
				Ok( self.people.managed_by( call )?.iter().any( |( id , _ )| *id == about.instance ) )
			}
		}
	}

	fn account_in( &self , person: Uuid , instance: Uuid ) -> Result<Option<Member>> {
		let own = self.people.accounts_of( person )?;
		Ok( own.into_iter().find( |account| account.instance == instance ) )
	}

	/// Those that the caller can let in.
	fn list( &self , call: &Call , _: &Input ) -> Result<Json> {
		let mut items = Vec::new();
		let mut all = self.people.database().view( all_asks )?;
		all.sort_by_key( |( _ , ask )| ask.at );
		for ( id , ask ) in all {
			let State::Open( about ) = &ask.state else { continue };
			if !self.is_for( call , about )? {
				continue;
			}
			let Some( instance ) = self.people.instance( about.instance ) else { continue };
			let account = self.account_in( ask.person , about.instance )?;
			let what = match &account {
				_ if about.doc.is_some() => "doc" ,
				None => "place" ,
				Some( account ) if account.is_over => "ended" ,
				Some( _ ) => "app" ,
			};
			let groups = match &account {
				Some( account ) if what == "app" => self.people.groups_with( account )? ,
				_ => Vec::new() ,
			};
			let groups = groups
				.into_iter()
				.map( |( id , name )| Json::object( [ ( "id" , id.into() ) , ( "name" , name.into() ) ] ) );
			let doc = about.doc.as_ref().map( |doc| {
				let ( collection , id ) = ( doc.collection.as_str() , doc.id.as_str() );
				Json::object( [ ( "collection" , collection.into() ) , ( "id" , id.into() ) ] )
			});
			items.push( Json::object( [
				( "id" , id.into() ) ,
				( "what" , what.into() ) ,
				( "name" , self.people.name_of( ask.person )?.into() ) ,
				( "account" , account.map( |account| account.id ).into() ) ,
				( "message" , ask.message.into() ) ,
				( "link" , ask.link.into() ) ,
				( "at" , ask.at.into() ) ,
				( "app" , self.apps.name_of( about.app ).into() ) ,
				( "instance" , instance.to_json() ) ,
				( "groups" , Json::List( groups.collect() ) ) ,
				( "doc" , doc.into() ) ,
			]));
		}
		Ok( Json::object( [ ( "items" , Json::List( items ) ) ] ) )
	}

	/// Opens the app to whoever asked, or to a group that they are in. Somebody who has no account
	/// in the instance gets one. A doc is shared by a browser, because the host cannot.
	fn let_in( &self , call: &Call , input: &Input ) -> Result<Json> {
		let ( ask , about ) = self.find( call , read_id( input )? )?;
		if about.doc.is_some() {
			return Err( Failure::not_possible( "Share it with them where it is." ).into() );
		}
		let account = match self.account_in( ask.person , about.instance )? {
			Some( account ) if account.is_over => {
				return Err( Failure::not_possible(
					"Their time here is over. Change that first." ,
				)
				.into() );
			}
			Some( account ) => account ,
			None => {
				let id = self.people.place_who_asked( call , ask.person , about.instance )?;
				self.people.member_in( id )?
			}
		};
		if !self.people.may_open( &account , about.app )? {
			let wrong = |_| Failure::bad_input( "group" , "group must be a UUID in lowercase." );
			let group =
				input.optional_text( "group" )?.map( str::parse ).transpose().map_err( wrong )?;
			self.people.open_app_to( call , about.app , &account , group )?;
		}
		self.people.note( call , NOTED[ 0 ] , &self.people.name_of( ask.person )? )?;
		self.look( Timestamp::now() )?;
		Ok( Json::Null )
	}

	/// Takes one off the list. Whoever asked hears nothing of that.
	fn drop( &self , call: &Call , input: &Input ) -> Result<Json> {
		let id = read_id( input )?;
		let ( ask , _ ) = self.find( call , id )?;
		let over = Ask { state: State::Over , ..ask };
		self.people.database().update( |tx| tx.replace( ASKS , &id.0 , &over ) )?;
		Ok( Json::Null )
	}
}
