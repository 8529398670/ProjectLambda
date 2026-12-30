//! Webhooks, those that come in and those that go out. An outgoing one is an address of another service that hears that a job has ended. An instance has
//! them in its `config.yaml`, each with a secret that the host made. They are signed as Standard
//! Webhooks says, so whoever gets one can check it with a library that is there already.

pub( crate ) mod incoming;
mod out;
mod send;

use std::collections::{ BTreeMap , HashMap , HashSet };
use std::fmt;
use std::sync::{ Arc , Mutex , PoisonError };

use anyhow::{ Result , bail };
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use jiff::Timestamp;
use serde::{ Deserialize , Serialize };
use zeroize::Zeroizing;

pub use self::incoming::Incoming;
pub( crate ) use self::incoming::{ Hook , rights_of };
#[ cfg( test ) ]
pub( crate ) use self::out::for_tests;
pub use self::out::{ Answer , Curl , Send };
use crate::backup::standing::Marks;
use crate::config::Network;
use crate::config::reader::Reader;
use crate::encryption::{ Uuid , hash_text };
use crate::json::Json;
use crate::people::{ Instance , People };
use crate::store::{ CALLBACKS , WriteTx };
use crate::wire::{ Call , Failure , Input , Kind , Registry , Verb };
use crate::{ names , yaml };

/// How a secret starts, as libraries for Standard Webhooks want it.
const SECRET_START: &str = "whsec_";
const SECRET_SIZE: usize = 32;

/// How many an instance can have.
const MOST: usize = 50;

/// One of them, as the instance has it.
#[ derive( Clone , PartialEq , Eq ) ]
pub struct Webhook {
	pub address: String ,
	/// As the other side has it.
	secret: Zeroizing<String> ,
}

/// Keeps the secret out of every log.
impl fmt::Debug for Webhook {
	fn fmt( &self , out: &mut fmt::Formatter<'_> ) -> fmt::Result {
		write!( out , "[webhook {}]" , self.address )
	}
}

impl Webhook {
	fn new( address: String ) -> Self {
		let key = STANDARD.encode( crate::encryption::random::<SECRET_SIZE>() );
		Self { address , secret: Zeroizing::new( format!( "{SECRET_START}{key}" ) ) }
	}

	fn key( &self ) -> Option<Zeroizing<Vec<u8>>> {
		let text = self.secret.strip_prefix( SECRET_START )?;
		STANDARD.decode( text ).ok().filter( |key| key.len() >= 24 ).map( Zeroizing::new )
	}
}

/// All webhooks of an instance: those that go out, and those that come in.
pub( crate ) type All = ( BTreeMap<String , Webhook> , BTreeMap<String , Hook> );

/// Reads those of an instance from the text of its `config.yaml`.
///
/// # Errors
///
/// With the line of each mistake, and never with a secret.
pub( crate ) fn read( text: &str ) -> Result<All> {
	let node = yaml::parse( text )?;
	let reader = Reader::default();
	let whole = reader.open( "" , Some( &node ) );
	let section = whole.child( "webhooks" );
	let mut found = BTreeMap::new();
	for ( name , _ ) in section.keys() {
		let one = section.child( name );
		let webhook = Webhook {
			address: one.text( "address" , "" ) ,
			secret: Zeroizing::new( one.text( "secret" , "" ) ) ,
		};
		if !names::is_plain( name ) {
			section.wrong( name , "is not a name: only a-z, 0-9, - and _ can be in it" );
		}
		if let Err( wrong ) = out::read_address( &webhook.address ) {
			one.wrong( "address" , wrong );
		}
		if webhook.key().is_none() {
			one.wrong( "secret" , "is not one that the host made. Make the webhook on its screen" );
		}
		one.finish();
		found.insert( name.to_owned() , webhook );
	}
	let ( section , mut hooks ) = ( whole.child( "hooks" ) , BTreeMap::new() );
	for ( name , _ ) in section.keys() {
		if !names::is_plain( name ) {
			section.wrong( name , "is not a name: only a-z, 0-9, - and _ can be in it" );
		}
		let one = section.child( name );
		hooks.insert( name.to_owned() , incoming::read( &one ) );
		one.finish();
	}
	let ( _ , problems ) = reader.finish();
	if !problems.is_empty() {
		let lines: Vec<_> = problems.iter().map( ToString::to_string ).collect();
		bail!( "{}" , lines.join( "; " ) );
	}
	Ok( ( found , hooks ) )
}

/// The outgoing ones, and what stands for where they go and for their secret, for what a restore has to
/// know.
pub( crate ) fn standing( webhooks: &BTreeMap<String , Webhook> ) -> Marks {
	let all = webhooks.iter();
	let mark = |one: &Webhook| hash_text( &format!( "{} {}" , *one.secret , one.address ) );
	all.map( |( name , webhook )| ( name.clone() , mark( webhook ) ) ).collect()
}

/// Removes the outgoing ones that are not among these, went somewhere else or had another secret.
pub( crate ) fn end_others( people: &People , instance: &Instance , standing: &Marks ) -> Result<usize> {
	let others: Vec<_> = self::standing( &instance.webhooks() )
		.into_iter()
		.filter( |( name , mark )| standing.get( name ) != Some( mark ) )
		.collect();
	others.iter().try_for_each( |( name , _ )| people.write_webhook( instance , name , None ) )?;
	Ok( others.len() )
}

/// What waits to be sent.
#[ derive( Clone , Debug , Serialize , Deserialize ) ]
struct Waiting {
	/// The webhook.
	name: String ,
	body: String ,
	made: Timestamp ,
	tries: u32 ,
}

fn place_of( at: Timestamp , id: Uuid ) -> Vec<u8> {
	let at = u64::try_from( at.as_millisecond() ).unwrap_or( 0 );
	[ &at.to_be_bytes()[ .. ] , id.as_bytes() ].concat()
}

/// What such a message says, in the form that Standard Webhooks has for all of them.
pub( crate ) fn body_of( kind: &str , at: Option<Timestamp> , data: &Json ) -> String {
	Json::object( [
		( "type" , kind.into() ) ,
		( "timestamp" , at.unwrap_or_else( Timestamp::now ).into() ) ,
		( "data" , data.clone() ) ,
	])
	.to_string()
}

/// Leaves a message for a webhook, which goes out in a moment.
pub( crate ) fn leave( tx: &WriteTx , name: &str , body: &str , now: Timestamp ) -> Result<()> {
	let one = Waiting { name: name.to_owned() , body: body.to_owned() , made: now , tries: 0 };
	tx.put( CALLBACKS , &place_of( now , Uuid::random() ) , &one )
}

/// How the last message of a webhook went.
#[ derive( Clone , Debug ) ]
struct Last {
	at: Timestamp ,
	/// What went wrong, if something did.
	wrong: Option<String> ,
}

/// The `webhooks.*` verbs, and what sends.
pub struct Webhooks {
	people: Arc<People> ,
	send: Box<dyn Send> ,
	/// Addresses at home that the owner allowed.
	private: Vec<Network> ,
	/// By the instance and the name.
	last: Mutex<BTreeMap<( Uuid , String ) , Last>> ,
	/// Those that did not take the last message, until when nothing goes there, and how often in a row.
	resting: Mutex<HashMap<( Uuid , String ) , ( Timestamp , u32 )>> ,
	/// Those that something is on its way to.
	busy: Mutex<HashSet<( Uuid , String )>> ,
	/// For which webhook each message is that waits, by the instance and its place. So a look at what
	/// is due reads no message a second time.
	names: Mutex<HashMap<Uuid , HashMap<Vec<u8> , String>>> ,
	/// What still has to be saved of messages that were sent, by the instance and their place: that
	/// they are gone, or when they are tried again.
	unsaved: Mutex<HashMap<Uuid , Unsaved>> ,
	/// Which one began last.
	served: Mutex<Option<( Uuid , String )>> ,
	/// How many messages were read.
	#[ cfg( test ) ]
	pub( crate ) reads: std::sync::atomic::AtomicUsize ,
	#[ cfg( test ) ]
	pub( crate ) is_disk_full: std::sync::atomic::AtomicBool ,
}

/// Where a message goes that is tried again, and how often it was tried.
type Later = ( Vec<u8> , u32 );

/// By the place that a message has until it is saved. There is nothing if it is gone.
type Unsaved = HashMap<Vec<u8> , Option<Later>>;

impl Webhooks {
	#[ must_use ]
	pub fn new( people: Arc<People> , private: Vec<Network> , send: Box<dyn Send> ) -> Arc<Self> {
		Arc::new( Self {
			people ,
			send ,
			private ,
			last: Mutex::default() ,
			resting: Mutex::default() ,
			busy: Mutex::default() ,
			names: Mutex::default() ,
			unsaved: Mutex::default() ,
			served: Mutex::default() ,
			#[ cfg( test ) ]
			reads: std::sync::atomic::AtomicUsize::default() ,
			#[ cfg( test ) ]
			is_disk_full: std::sync::atomic::AtomicBool::default() ,
		})
	}

	/// Adds the verbs of this module. They are for instance admins.
	pub fn register( self: &Arc<Self> , registry: &mut Registry ) {
		type Run = fn( &Webhooks , &Instance , &Input ) -> Result<Json>;
		let verbs: [ ( _ , _ , Run ); 4 ] = [
			( "webhooks.list" , false , |all , instance , _| Ok( all.list( instance ) ) ) ,
			( "webhooks.remove" , true , Self::remove ) ,
			( "webhooks.save" , true , Self::save ) ,
			( "webhooks.test" , true , Self::test ) ,
		];
		for ( name , changes , run ) in verbs {
			let all = Arc::clone( self );
			let verb = Verb { name , callers: &[ Kind::Session ] , changes , before_setup: false };
			registry
				.add( verb , move |call , input| run( &all , &*all.instance( call , input )? , input ) );
		}
	}

	fn instance( &self , call: &Call , input: &Input ) -> Result<Arc<Instance>> {
		let none = || Failure::not_found( "There is no such instance." );
		let id: Uuid = input.text( "instance" )?.parse().map_err( |_| none() )?;
		self.people.check_runs( call.signed_in()?.person , id )?;
		Ok( self.people.instance( id ).ok_or_else( none )? )
	}

	fn list( &self , instance: &Instance ) -> Json {
		let last = self.last.lock().unwrap_or_else( PoisonError::into_inner );
		let all = instance.webhooks();
		let items = all.iter().map( |( name , webhook )| {
			let last = last.get( &( instance.id , name.clone() ) );
			Json::object( [
				( "name" , name.as_str().into() ) ,
				( "address" , webhook.address.as_str().into() ) ,
				( "at" , last.map( |last| last.at ).into() ) ,
				( "wrong" , last.and_then( |last| last.wrong.clone() ).into() ) ,
			])
		});
		Json::object( [ ( "items" , Json::List( items.collect() ) ) ] )
	}

	/// Saves one. The answer has its secret only if that is new, and it is not shown again.
	fn save( &self , instance: &Instance , input: &Input ) -> Result<Json> {
		let ( name , address ) = ( input.text( "name" )? , input.text( "address" )?.trim() );
		if !names::is_plain( name ) {
			let message = "Only a-z, 0-9, - and _ can be in a name.";
			return Err( Failure::bad_input( "name" , message ).into() );
		}
		out::read_address( address )
			.map_err( |wrong| Failure::bad_input( "address" , &format!( "The address {wrong}." ) ) )?;
		let all = instance.webhooks();
		let before = all.get( name ).filter( |_| !input.flag( "new_secret" ).unwrap_or( false ) );
		if !all.contains_key( name ) && all.len() >= MOST {
			let message = format!( "An instance can have {MOST} webhooks." );
			return Err( Failure::not_possible( &message ).into() );
		}
		let webhook = match before {
			Some( before ) => Webhook { address: address.to_owned() , ..before.clone() } ,
			None => Webhook::new( address.to_owned() ) ,
		};
		let secret = before.is_none().then( || webhook.secret.to_string() );
		self.people.write_webhook( instance , name , Some( webhook ) )?;
		Ok( Json::object( [ ( "secret" , secret.into() ) ] ) )
	}

	fn remove( &self , instance: &Instance , input: &Input ) -> Result<Json> {
		self.people.write_webhook( instance , input.text( "name" )? , None )?;
		Ok( Json::Null )
	}

	/// Sends something at once, and says how that went.
	fn test( &self , instance: &Instance , input: &Input ) -> Result<Json> {
		let name = input.text( "name" )?;
		let all = instance.webhooks();
		let webhook =
			all.get( name ).ok_or_else( || Failure::not_found( "There is no such webhook." ) )?;
		let body = body_of( "test" , None , &Json::object( [ ( "webhook" , name.into() ) ] ) );
		let answer = self.send_one( webhook , Uuid::random() , &body , Timestamp::now() );
		let wrong = answer.wrong();
		self.note( instance.id , name , wrong.clone() );
		Ok( Json::object( [ ( "wrong" , wrong.into() ) ] ) )
	}

	fn note( &self , instance: Uuid , name: &str , wrong: Option<String> ) {
		let mut last = self.last.lock().unwrap_or_else( PoisonError::into_inner );
		last.insert( ( instance , name.to_owned() ) , Last { at: Timestamp::now() , wrong } );
	}
}

impl Webhook {
	/// For the `config.yaml` of the instance.
	pub( crate ) fn settings( &self ) -> [ ( &'static str , String ); 2 ] {
		[ ( "address" , self.address.clone() ) , ( "secret" , self.secret.to_string() ) ]
	}
}

#[ cfg( test ) ]
impl Instance {
	/// Has a webhook go to a server of a test, which has no certificate.
	pub( crate ) fn point_webhook( &self , name: &str , address: &str ) {
		let mut all = BTreeMap::clone( &self.webhooks() );
		all.get_mut( name ).unwrap().address = address.to_owned();
		self.set_webhooks( all );
	}
}
