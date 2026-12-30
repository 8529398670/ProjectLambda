//! The sealed connection between a shell and the host. Whatever carries the traffic
//! sees who talks to the host, when and how much, and nothing else.
//!
//! The shell opens one with two shared secrets, one for the host's own key and one
//! for a key that is thrown away. After that, each request and each answer is sealed
//! under the number of the request. The host remembers which numbers it took, so
//! nothing is done twice, and it can say so after a connection broke.

mod memory;
mod numbers;
#[ cfg( test ) ]
mod tests;

use std::sync::Arc;
use std::time::{ Duration , Instant };

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;

use crate::encryption::{
	BOX_PUBLIC_SIZE , BoxKey , BoxPublicKey , CARRIER_SIZE , ConnectionKeys , Statement , Uuid , Way ,
	open_beside , open_message , seal_beside , seal_event , seal_message ,
};
use crate::json::Json;
use crate::log;
use crate::room::{ Held , HeldBytes , Part , Seat , Share };
use crate::wire::{
	Beside , Came , Cookie , Dispatcher , Envelope , Failure , Follows , Input , Sent , SignedIn , Site ,
	not_read ,
};
use memory::{ Memory , State , Whose };

/// The first byte of what opens a connection, which names this way of doing it.
const FORM: u8 = 1;
const OPENING_SIZE: usize = 1 + BOX_PUBLIC_SIZE + CARRIER_SIZE;

/// What stands before a sealed request: the connection and the number.
pub const PLACE_SIZE: usize = 16 + 8;

/// The biggest request of someone who is not signed in, in bytes. Anyone can send those, and
/// signing in takes much less.
pub const STRANGER_SIZE: u64 = 96 * 1024;

const OPEN: &str = "connection.open";

/// Every sealed connection of this host.
pub struct Connections {
	key: BoxKey ,
	public: BoxPublicKey ,
	dispatcher: Arc<Dispatcher> ,
	/// The host's own address.
	main: String ,
	/// The size of the biggest request, in bytes.
	call_size: u64 ,
	memory: Memory ,
}

/// What comes with a sealed message and is not in it.
pub struct Outside {
	/// The address that it was sent to.
	pub site: Site ,
	/// A piece of a file, or nothing if the way it came has none.
	pub beside: Option<Vec<u8>> ,
	pub origin: Option<String> ,
	pub cookie: String ,
	pub browser: String ,
	/// As in [`Sent`].
	pub visitor: String ,
	/// How long the visitor has to wait, if they sent too much.
	pub wait: Option<Duration> ,
	pub take_try: Option<Box<dyn Fn() -> Option<Duration> + Send>> ,
	/// As in [`Sent`].
	pub part: Option<Part> ,
	pub seat: Seat ,
	pub can_follow: bool ,
}

/// Who a message is from, before anybody opened it.
#[ derive( Clone , Copy , Debug , PartialEq , Eq ) ]
pub enum By {
	Visitor ,
	Person( SignedIn ) ,
	/// Somebody with an API key.
	Script( SignedIn ) ,
}

/// The answer to a sealed message.
#[ derive( Debug ) ]
pub enum Answer {
	Sealed {
		body: Vec<u8> ,
		/// As in an [`Envelope`]. Only the browser can keep it, so it stays outside.
		set_cookie: Option<Cookie> ,
		/// The memory that the body takes.
		held: Option<Held> ,
		/// A piece of a file, sealed for the shell already.
		piece: Option<Box<HeldBytes>> ,
		/// What comes after it.
		events: Option<Events> ,
	} ,
	/// There is no such connection, or not for this message. Nothing was done.
	Ended ,
}

/// What comes after an answer, each sealed for its place.
#[ derive( Debug ) ]
pub struct Events {
	pub follower: Box<Follows> ,
	keys: Arc<ConnectionKeys> ,
	connection: Uuid ,
	message: u64 ,
	last: u64 ,
}

impl Events {
	/// Seals the next one.
	pub fn seal( &mut self , event: &str ) -> Vec<u8> {
		self.last += 1;
		seal_event(
			&self.keys.to_shell ,
			self.connection ,
			self.message ,
			self.last ,
			event.as_bytes() ,
		)
	}
}

impl Connections {
	#[ must_use ]
	pub fn new( key: BoxKey , dispatcher: Arc<Dispatcher> , main: String , call_size: u64 ) -> Self {
		let ( public , memory ) = ( key.public() , Memory::new( Instant::now() ) );
		Self { key , public , dispatcher , main , call_size , memory }
	}

	/// What a shell seals the first secret to.
	#[ must_use ]
	pub fn public( &self ) -> &BoxPublicKey {
		&self.public
	}

	/// Makes a connection and gives what the shell needs to work out the same keys.
	///
	/// # Errors
	///
	/// `bad_request` if it is not what a shell sends.
	pub fn connect( &self , sent: &[ u8 ] ) -> Result<Vec<u8> , Failure> {
		let wrong = || Failure::bad_request( "This does not open a connection." );
		let [ FORM , rest @ .. ] = sent else { return Err( wrong() ) };
		if sent.len() != OPENING_SIZE {
			return Err( wrong() );
		}
		let ( one_time , carrier ) = rest.split_at( BOX_PUBLIC_SIZE );
		let one_time = BoxPublicKey::read( one_time ).map_err( |_| wrong() )?;
		let first = self.key.receive( carrier ).map_err( |_| wrong() )?;
		let ( carrier , second ) = one_time.share();
		let id = Uuid::random();
		let answered = [ id.as_bytes() , &carrier ].concat();
		let keys = ConnectionKeys::new( &self.public , sent , &answered , &first , &second );
		self.memory.add( id , keys , Instant::now() );
		Ok( answered )
	}

	/// How big the request in a message can be, and from which share its memory comes. That is
	/// decided before the message is read, and `start` is how it begins. There is no answer for a
	/// connection that ended.
	#[ must_use ]
	pub fn size_for( &self , start: &[ u8 ] , cookie: &str , site: &Site ) -> Option<( u64 , Share , By )> {
		let id = Uuid::from_slice( start.get( ..16 )? ).ok()?;
		let session = match self.memory.find( id , Instant::now() )?.1 {
			State::Open( Whose::Script( whose ) ) => {
				return Some( ( self.call_size , Share::Known , By::Script( whose ) ) );
			}
			// Whoever kept a connection of a device that was removed gets no more than strangers.
			State::Open( whose ) => self
				.signed_in_by( cookie , site )
				.filter( |found| Whose::Session( found.session ) == whose ) ,
			// It can bring a request along, of whoever has this cookie.
			State::New => self.signed_in_by( cookie , site ) ,
			State::Opening | State::Closed => return None ,
		};
		let is_known = session.is_some();
		let by = session.map_or( By::Visitor , By::Person );
		Some( ( self.size_of( is_known ) , share_of( is_known ) , by ) )
	}

	fn signed_in_by( &self , cookie: &str , site: &Site ) -> Option<SignedIn> {
		self.dispatcher.callers().by_cookie( cookie , site ).ok()?
	}

	fn size_of( &self , is_known: bool ) -> u64 {
		if is_known { self.call_size } else { self.call_size.min( STRANGER_SIZE ) }
	}

	/// Handles one sealed message. It can wait for the disk or for a lambda.
	#[ must_use ]
	pub fn answer( &self , message: &[ u8 ] , outside: Outside ) -> Answer {
		self.try_answer( message , outside ).unwrap_or( Answer::Ended )
	}

	fn try_answer( &self , message: &[ u8 ] , mut outside: Outside ) -> Option<Answer> {
		let ( place , sealed ) = message.split_at_checked( PLACE_SIZE )?;
		let ( id , number ) = place.split_at( 16 );
		let id = Uuid::from_slice( id ).ok()?;
		let number = u64::from_be_bytes( number.try_into().ok()? );
		let ( keys , state ) = self.memory.find( id , Instant::now() )?;
		let request = open_message( &keys.to_host , Way::ToHost , id , number , sealed ).ok()?;

		let whose = match state {
			State::Open( whose ) => whose ,
			_ => Whose::Nobody ,
		};
		let mut broken = None;
		if let Whose::Session( session ) = whose {
			// With any other cookie, or none, the message is left as if it never came.
			match self.dispatcher.callers().by_cookie( &outside.cookie , &outside.site ) {
				Ok( found ) if found.is_some_and( |found| found.session == session ) => {}
				Ok( _ ) => return None ,
				Err( error ) => {
					log!( "[error] the session of a connection: {error:#}" );
					broken = Some( Failure::host_failed() );
				}
			}
		}
		if !self.memory.take( id , number , state , Instant::now() ) {
			return None;
		}

		// From here on the number is used, so there is one sealed answer to it and never
		// another.
		let size = request.len() as u64;
		// The request that comes along with an opening is looked at there.
		let most = self.size_of( whose != Whose::Nobody || state == State::New );
		let refused = broken
			.or_else( || outside.wait.map( Failure::too_many_requests ) )
			.or_else( || ( size > most ).then( || Failure::too_big( most , size ) ) );
		let envelope = match refused {
			Some( failure ) => Envelope::failed( Uuid::random() , failure ) ,
			// Nothing can follow the request that comes along with an opening.
			None if state == State::New => {
				self.open( id , &keys , &request , Outside { can_follow: false , ..outside } )
			}
			None => {
				let beside = outside.beside.take();
				let beside = match ( whose , beside ) {
					// Nobody but this connection sealed what a script sends along.
					( Whose::Script( _ ) , Some( sealed ) ) if !sealed.is_empty() => {
						open_beside( &keys.to_host , id , number , &sealed ).ok().map( Some )
					}
					( _ , beside ) => Some( beside ) ,
				};
				match beside {
					Some( beside ) => {
						self.pass_on( request , whose , &keys , Outside { beside , ..outside } )
					}
					None => {
						let message = "What came with this request was changed on the way.";
						Envelope::failed( Uuid::random() , Failure::bad_request( message ) )
					}
				}
			}
		};
		let body = envelope.write();
		let held = envelope.held;
		let body = seal_message( &keys.to_shell , Way::ToShell , id , number , body.as_bytes() );
		let ( mut piece , mut events ) = ( None , None );
		match envelope.beside {
			Some( Beside::Piece( mut given ) ) => {
				if matches!( whose , Whose::Script( _ ) ) {
					given.bytes = seal_beside( &keys.to_shell , id , number , &given.bytes );
				}
				piece = Some( Box::new( given ) );
			}
			Some( Beside::Follow( follower ) ) => {
				events =
					Some( Events { follower , keys , connection: id , message: number , last: 0 } );
			}
			_ => {}
		}
		Some( Answer::Sealed { body , set_cookie: envelope.set_cookie , held , piece , events } )
	}

	/// Lets the dispatcher answer a request that came sealed.
	fn pass_on(
		&self ,
		body: Vec<u8> ,
		whose: Whose ,
		keys: &ConnectionKeys ,
		outside: Outside ,
	) -> Envelope {
		let session = if let Whose::Session( session ) = whose { Some( session ) } else { None };
		let came =
			if matches!( whose , Whose::Script( _ ) ) { Came::Script } else { Came::Sealed( session ) };
		self.dispatcher.answer( Sent {
			body ,
			beside: outside.beside ,
			came ,
			handshake: Some( keys.hash ) ,
			site: outside.site ,
			bearer: None ,
			// Nobody proved that this cookie is theirs.
			cookie: if session.is_some() { outside.cookie } else { String::new() } ,
			origin: outside.origin ,
			idempotency_key: None ,
			browser: outside.browser ,
			visitor: outside.visitor ,
			take_try: outside.take_try ,
			part: outside.part ,
			seat: outside.seat ,
			can_follow: outside.can_follow ,
		})
	}

	/// Answers the first message of a connection.
	fn open( &self , id: Uuid , keys: &ConnectionKeys , request: &[ u8 ] , outside: Outside ) -> Envelope {
		let started = Instant::now();
		let ( mut code , mut set_cookie , mut held ) = ( "-".to_owned() , None , None );
		let mut beside = None;
		let share = share_of( self.signed_in_by( &outside.cookie , &outside.site ).is_some() );
		let mut request_id = Uuid::random();
		let outcome = read_opening( request , Held::within( share , outside.part.clone() ) ).and_then(
			|opening| {
				request_id = opening.request_id.unwrap_or( request_id );
				let is_elsewhere = outside
					.origin
					.as_ref()
					.is_some_and( |origin| *origin != outside.site.address );
				if is_elsewhere && opening.key.is_none() {
					return Err( Failure::wrong_origin() );
				}
				let whose = match &opening.key {
					Some( key ) => self.script_of( key , &outside )? ,
					None => self
						.session_of( opening.signature.as_deref() , keys , &outside )?
						.map_or( Whose::Nobody , Whose::Session ) ,
				};
				let is_known = whose != Whose::Nobody;
				let is_removed =
					!is_known && self.is_removed( opening.signature.as_deref() , keys , &outside );
				let others = opening.old.iter().filter( |old| old.connection != id );
				let taken = others.map( |old| {
					let taken = self.memory.close( old.connection , &old.numbers );
					Json::object( [
						( "connection" , old.connection.into() ) ,
						( "taken" , taken.into() ) ,
					])
				});
				let taken = Json::List( taken.collect() );
				let remembers = self.memory.remembers( Instant::now() ).as_millis();
				self.memory.open( id , whose );
				// A browser signs in at the host's own address, and at that of an app nothing
				// else says where that is.
				let main = outside.site.app.map( |_| self.main.clone() );
				let most = self.size_of( is_known );
				let first = opening.request.map( |request| {
					let size = request.len() as u64;
					let envelope = if size > most {
						Envelope::failed( Uuid::random() , Failure::too_big( most , size ) )
					} else {
						self.pass_on( request.into_bytes() , whose , keys , outside )
					};
					let written = Json::Text( envelope.write() );
					( set_cookie , held , beside ) =
						( envelope.set_cookie , envelope.held , envelope.beside );
					written
				});
				let mut answer = vec![
					( "signed_in" , is_known.into() ) ,
					( "call_size" , most.into() ) ,
					( "remembers_ms" , u64::try_from( remembers ).unwrap_or( u64::MAX ).into() ) ,
					( "old" , taken ) ,
					( "answer" , first.unwrap_or( Json::Null ) ) ,
				];
				answer.extend( main.map( |main| ( "main" , main.into() ) ) );
				// So that it wipes what it has.
				answer.extend( is_removed.then( || ( "removed" , true.into() ) ) );
				Ok( Json::object( answer ) )
			} ,
		);
		if let Err( failure ) = &outcome {
			code = failure.code.to_string();
		}
		let envelope = Envelope { request_id , outcome , set_cookie , held , beside , is_job: false };
		let took = started.elapsed().as_secs_f64() * 1000.0;
		log!( "[call] {request_id} {OPEN} {} {code} {took:.1}ms" , envelope.status() );
		envelope
	}

	/// Whether a key that somebody showed is a good API key. A wrong one is a try, as with a
	/// link.
	fn script_of( &self , key: &str , outside: &Outside ) -> Result<Whose , Failure> {
		if let Some( whose ) = self.dispatcher.whose_key( key ) {
			return Ok( Whose::Script( whose ) );
		}
		let wait = outside.take_try.as_ref().and_then( |take_try| take_try() );
		Err( wait.map_or_else( Failure::key_ended , Failure::too_many_requests ) )
	}

	/// Finds the session that a connection belongs to. Without a signature it is
	/// nobody's, whatever cookie came with it.
	fn session_of(
		&self ,
		signature: Option<&str> ,
		keys: &ConnectionKeys ,
		outside: &Outside ,
	) -> Result<Option<Uuid> , Failure> {
		let Some( signature ) = signature else { return Ok( None ) };
		let signature =
			URL_SAFE_NO_PAD.decode( signature ).map_err( |_| Failure::bad_signature() )?;
		let callers = self.dispatcher.callers();
		let find = || -> anyhow::Result<_> {
			let Some( found ) = callers.by_cookie( &outside.cookie , &outside.site )? else {
				return Ok( None );
			};
			Ok( callers.device_of( found.session )?.map( |device| ( found.session , device ) ) )
		};
		let found = find().map_err( |error| {
			log!( "[error] the session of a new connection: {error:#}" );
			Failure::host_failed()
		})?;
		let Some( ( session , device ) ) = found else { return Ok( None ) };
		device
			.check( &Statement::connection_open( &keys.hash ) , &signature )
			.map_err( |_| Failure::bad_signature() )?;
		Ok( Some( session ) )
	}

	/// Whether this is a browser that somebody removed. Only that one itself can find out.
	fn is_removed(
		&self ,
		signature: Option<&str> ,
		keys: &ConnectionKeys ,
		outside: &Outside ,
	) -> bool {
		let Some( signature ) = signature.and_then( |text| URL_SAFE_NO_PAD.decode( text ).ok() ) else {
			return false;
		};
		let found = self.dispatcher.callers().removed_device( &outside.cookie , &outside.site );
		let device = found.unwrap_or_else( |error| {
			log!( "[error] the removed device of a new connection: {error:#}" );
			None
		});
		let statement = Statement::connection_open( &keys.hash );
		device.is_some_and( |device| device.check( &statement , &signature ).is_ok() )
	}
}

/// What a shell says when it opens a connection.
struct Opening {
	request_id: Option<Uuid> ,
	/// Over the hash of the connection, by the device that is signed in.
	signature: Option<String> ,
	/// The API key of a script, in place of a signature.
	key: Option<String> ,
	/// The connections it had before, with the messages that got no answer.
	old: Vec<Old> ,
	/// Its first request, exactly as it would be sent by itself.
	request: Option<String> ,
}

struct Old {
	connection: Uuid ,
	numbers: Vec<u64> ,
}

fn share_of( is_known: bool ) -> Share {
	if is_known { Share::Known } else { Share::Strangers }
}

fn read_opening( request: &[ u8 ] , held: Held ) -> Result<Opening , Failure> {
	let object = |value| match value {
		Json::Object( object ) => Ok( Input::from( object ) ) ,
		_ => Err( Failure::bad_request( "The request is not an object." ) ) ,
	};
	let ( fields , _held ) = Json::parse_request( request , held ).map_err( not_read )?;
	let fields = object( fields )?;
	if fields.optional_text( "verb" )? != Some( OPEN ) {
		return Err( Failure::bad_request( "A connection starts with connection.open." ) );
	}
	let input = Input::from( fields.object( "input" )?.clone() );
	let mut old = Vec::new();
	for value in input.optional_list( "old" )?.unwrap_or_default() {
		let value = object( value.clone() )?;
		let connection = read_id( value.text( "connection" )? )?;
		let numbers = value.list( "numbers" )?.iter().map( |number| match number {
			Json::Number( digits ) => digits.parse().ok() ,
			_ => None ,
		});
		let numbers = numbers
			.collect::<Option<_>>()
			.ok_or_else( || Failure::bad_input( "old" , "numbers must be whole numbers." ) )?;
		old.push( Old { connection , numbers } );
	}
	Ok( Opening {
		request_id: fields.optional_text( "request_id" )?.map( read_id ).transpose()? ,
		signature: input.optional_text( "signature" )?.map( str::to_owned ) ,
		key: input.optional_text( "key" )?.map( str::to_owned ) ,
		old ,
		request: input.optional_text( "request" )?.map( str::to_owned ) ,
	})
}

fn read_id( text: &str ) -> Result<Uuid , Failure> {
	text.parse().map_err( |_| Failure::bad_request( "An ID must be a UUID in lowercase." ) )
}
