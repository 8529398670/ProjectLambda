//! The addresses of the sealed connection. What is inside it is decided in
//! `connection`.

use std::sync::atomic::{ AtomicBool , Ordering };
use std::sync::{ Arc , OnceLock , PoisonError };
use std::time::{ Duration , Instant };

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use bytes::Bytes;
use hyper::Request;
use hyper::body::Incoming;
use hyper::header::{ CONTENT_TYPE , HeaderValue , ORIGIN , USER_AGENT };
use tokio::sync::mpsc::{ Receiver , Sender , channel };
use tokio::sync::{ OwnedSemaphorePermit , Semaphore , TryAcquireError };
use tokio::task::spawn_blocking;
use tokio::time::timeout;

use super::api::Copies;
use super::body::Body;
use super::{ Response , Server , api };
use crate::connection::{ Answer , By , Events , Outside };
use crate::encryption::BODY_GROWS;
use crate::log;
use crate::room::{ Held , HeldBytes , Seat , Share };
use crate::wire::{ Failure , Follows , Site };

pub const KEY_PATH: &str = "/_host/key";
pub const CONNECT_PATH: &str = "/_host/connect";
pub const SEALED_PATH: &str = "/_host/sealed";
/// The same, with a piece of a file after the message.
pub const BYTES_PATH: &str = "/_host/sealed-bytes";

/// The same, but after the answer there can be more: what happens in a job, as it happens. Every
/// part of it is an event of its own, in Base64.
pub const STREAM_PATH: &str = "/_host/sealed-stream";

/// How many streams one browser can have open, and all browsers of one person.
pub const MOST_STREAMS: usize = 12;
pub const MOST_STREAMS_OF_PERSON: usize = 48;

/// The same for one address from which people come with links, and for all of those.
pub const MOST_STREAMS_OF_VISITOR: usize = 12;
pub const MOST_STREAMS_OF_VISITORS: usize = 200;

/// How long to wait before another one is tried, if they have that many.
const NO_STREAM: Duration = Duration::from_secs( 5 );

/// How often something goes over a stream in which nothing happens. Whatever is in between would
/// close it otherwise.
const SIGN_OF_LIFE: Duration = Duration::from_secs( 20 );

/// How long a browser can leave what was sent to it.
const LONGEST_REST: Duration = Duration::from_secs( 60 );

/// The last thing in a stream that is complete. Without it, the browser comes back for the rest.
const END: &str = r#"{"kind":"end"}"#;

/// What goes to a lambda when nothing happens.
const STILL: &str = r#"{"kind":"still"}"#;

const EVENTS: &str = "text/event-stream";
const BYTES: &str = "application/octet-stream";

/// How many bytes say how long the message before a piece is.
const LENGTH: usize = 4;

/// More than what opens a connection needs.
const CONNECT_LIMIT: u64 = 4096;

/// How much more than the biggest request is still read: what sealing adds, and room
/// to say in a sealed answer that a request is too big. The shell knows the size and
/// does not send one.
const SEALED_ROOM: u64 = 128 * 1024;

/// Whether sealed messages go to this path.
pub fn is_sealed( path: &str ) -> bool {
	[ SEALED_PATH , BYTES_PATH , STREAM_PATH ].contains( &path )
}

impl Server {
	/// A place for a stream of somebody who is not signed in. Only a link has any for them.
	fn stream_of_visitor(
		&self ,
		visitor: &str ,
	) -> Result<Vec<OwnedSemaphorePermit> , TryAcquireError> {
		let mut all = self.visitors.lock().unwrap_or_else( PoisonError::into_inner );
		all.retain( |_ , one| Arc::strong_count( one ) > 1 );
		let new = || Arc::new( Semaphore::new( MOST_STREAMS_OF_VISITOR ) );
		let own = Arc::clone( all.entry( visitor.to_owned() ).or_insert_with( new ) );
		drop( all );
		[ own , Arc::clone( &self.visitor_streams ) ]
			.into_iter()
			.map( Semaphore::try_acquire_owned )
			.collect()
	}

	pub( super ) fn host_key( &self ) -> Response {
		bytes( self.connections.public().as_bytes().to_vec() )
	}

	/// Makes a connection. Nothing here is secret yet, so a refusal is a plain
	/// envelope.
	pub( super ) async fn connect(
		self: Arc<Self> ,
		site: &Site ,
		request: Request<Incoming> ,
	) -> Response {
		// It takes no more than the headers can.
		let limit = async |_: &[ u8 ]| ( CONNECT_LIMIT , None );
		let ( parts , body , _held ) = match api::take( request , BYTES , Copies::Two , limit ).await {
			Ok( taken ) => taken ,
			Err( response ) => return *response ,
		};
		// A script says nothing. A browser always does.
		let origin = api::text_of( &parts.headers , &ORIGIN );
		let is_client =
			|origin: &String| site.app.is_none() && self.dispatcher.has_client_at( origin );
		if origin.is_some_and( |origin| origin != site.address && !is_client( &origin ) ) {
			return api::failed( Failure::wrong_origin() );
		}
		// It is a millisecond of pure work, so it does not wait with the others.
		match spawn_blocking( move || self.connections.connect( &body ) ).await {
			Ok( Ok( answer ) ) => bytes( answer ) ,
			Ok( Err( failure ) ) => api::failed( failure ) ,
			Err( error ) => {
				log!( "[error] a connection was not made: {error}" );
				api::failed( Failure::host_failed() )
			}
		}
	}

	/// Answers a sealed message. The HTTP status says nothing about what is in it.
	///
	/// At one of the addresses a piece of a file can come with it, and with its answer. The
	/// length of the message is in front then, in four bytes. The piece is sealed for whoever can
	/// open the file, so the connection does not seal it again. At another one the answer is the
	/// first event of a stream.
	pub( super ) async fn sealed(
		self: Arc<Self> ,
		visitor: String ,
		site: Site ,
		request: Request<Incoming> ,
	) -> Response {
		let ( server , cookie , at ) =
			( Arc::clone( &self ) , self.read_cookie( request.headers() ) , site.clone() );
		let ( is_known , one ) = ( AtomicBool::new( true ) , OnceLock::new() );
		let has_bytes = request.uri().path() == BYTES_PATH;
		let is_stream = request.uri().path() == STREAM_PATH;
		let copies = if has_bytes { Copies::One } else { Copies::Two };
		let piece = self.settings.piece_size + BODY_GROWS as u64;
		let limit = async |start: &[ u8 ]| {
			let start = start[ if has_bytes { LENGTH } else { 0 }.. ].to_vec();
			let found =
				spawn_blocking( move || server.connections.size_for( &start , &cookie , &at ) );
			let found = found.await.ok().flatten();
			is_known.store( found.is_some() , Ordering::Relaxed );
			let ( size , share , by ) = found.unwrap_or( ( 0 , Share::Strangers , By::Visitor ) );
			let ( size , share ) = if has_bytes && by != By::Visitor {
				( size + piece , Share::Files )
			} else {
				( size , share )
			};
			let known = match by {
				By::Visitor => None ,
				By::Person( one ) | By::Script( one ) => Some( self.one_of( one ) ) ,
			};
			let part = known.as_ref().map( |known| known.part.clone() );
			let held = match &known {
				Some( known ) if share == Share::Files => Held::of_one( share , part , known.asker ) ,
				_ => Held::within( share , part ) ,
			};
			let _ = one.set( known );
			( size + SEALED_ROOM , Some( held ) )
		};
		let ( parts , body , held ) = match api::take( request , BYTES , copies , limit ).await {
			Ok( taken ) => taken ,
			// The shell makes a new connection and sends the same again, however big it is.
			Err( response ) => {
				let _ = self.count_visit( &visitor );
				return if is_known.load( Ordering::Relaxed ) { *response } else { ended() };
			}
		};
		if !is_known.load( Ordering::Relaxed ) {
			let _ = self.count_visit( &visitor );
			return ended();
		}
		let ( body , beside ) = if has_bytes {
			let Some( ( body , beside ) ) = split( body ) else { return ended() };
			( body , Some( beside ) )
		} else {
			( body , None )
		};
		let one = one.into_inner().flatten();
		// A new connection has no session yet, and nothing can follow its first message.
		let stream = is_stream.then( || match &one {
			Some( one ) => one.stream() ,
			None => self.stream_of_visitor( &visitor ) ,
		});
		let is_visitor = one.is_none();
		let wait = if is_visitor { self.count_visit( &visitor ) } else { None };
		let wait = wait.or_else( || matches!( stream , Some( Err( _ ) ) ).then_some( NO_STREAM ) );
		let stream = stream.and_then( Result::ok );
		let seat = Seat::in_all( &self.turns_of( one.as_ref() ) ).await;
		let outside = Outside {
			site ,
			beside ,
			origin: api::text_of( &parts.headers , &ORIGIN ) ,
			cookie: self.read_cookie( &parts.headers ) ,
			browser: api::text_of( &parts.headers , &USER_AGENT ).unwrap_or_default() ,
			visitor: visitor.clone() ,
			wait ,
			take_try: Some( self.count_tries( visitor ) ) ,
			part: one.map( |one| one.part ) ,
			seat: seat.clone() ,
			can_follow: stream.is_some() ,
		};
		let server = Arc::clone( &self );
		match spawn_blocking( move || {
			let _held = held;
			let answer = server.connections.answer( &body , outside );
			seat.leave();
			answer
		})
		.await
		{
			Ok( Answer::Sealed { body , set_cookie , held , piece , events } ) => {
				let mut response = if is_stream {
					let first = event_of( &body );
					let ( sender , receiver ) = channel( 1 );
					tokio::spawn( send_events( first , events , sender , ( stream , held ) ) );
					events_of( receiver )
				} else if has_bytes {
					let length = u32::try_from( body.len() ).unwrap_or( u32::MAX ).to_be_bytes();
					let body = Bytes::from_owner( HeldBytes { bytes: body , held } );
					let piece =
						piece.map( |piece| Bytes::from_owner( *piece ) ).unwrap_or_default();
					bytes_of( Body::of( [ Bytes::copy_from_slice( &length ) , body , piece ] ) )
				} else {
					bytes_held( body , held )
				};
				self.give_cookie( &mut response , set_cookie.as_ref() );
				response
			}
			Ok( Answer::Ended ) => ended() ,
			Err( error ) => {
				log!( "[error] a sealed call ended without an answer: {error}" );
				api::failed( Failure::host_failed() )
			}
		}
	}
}

/// Writes one sealed part of a stream.
fn event_of( sealed: &[ u8 ] ) -> String {
	format!( "data: {}\n\n" , STANDARD.encode( sealed ) )
}

fn events_of( events: Receiver<Bytes> ) -> Response {
	let mut response = Response::new( Body::Events( events ) );
	response.headers_mut().insert( CONTENT_TYPE , HeaderValue::from_static( EVENTS ) );
	response
}

/// Sends the answer and then every event, until there will be no more, nobody listens any more,
/// or the host stops. `_kept` goes with the stream.
async fn send_events(
	first: String ,
	events: Option<Events> ,
	sender: Sender<Bytes> ,
	_kept: impl Send ,
) {
	let send = async |text: String| {
		timeout( LONGEST_REST , sender.send( text.into() ) ).await.is_ok_and( |sent| sent.is_ok() )
	};
	if !send( first ).await {
		return;
	}
	let Some( mut events ) = events else { return };
	let mut sent = Instant::now();
	while !events.follower.is_cut() && !sender.is_closed() {
		let ( found , is_end ) = events.follower.take().await;
		let end = is_end.then( || END.to_owned() );
		let new: String =
			found.into_iter().chain( end ).map( |event| event_of( &events.seal( &event ) ) ).collect();
		if !new.is_empty() {
			if !send( new ).await || is_end {
				return;
			}
			sent = Instant::now();
		} else if sent.elapsed() >= SIGN_OF_LIFE {
			if !send( ":\n\n".to_owned() ).await {
				return;
			}
			sent = Instant::now();
		}
		// A stream that nobody takes any more makes room for the next one at once.
		tokio::select! {
			() = events.follower.wait() => {}
			() = sender.closed() => return ,
		}
	}
}

/// Sends what an always-on lambda watches, as it is. What nothing happens in says so, because a
/// lambda cannot tell a silent stream from a broken one.
pub( super ) fn plain_events( mut follows: Follows ) -> Response {
	let ( sender , receiver ) = channel( 1 );
	tokio::spawn( async move {
		let mut sent = Instant::now();
		while !follows.is_cut() && !sender.is_closed() {
			let ( mut found , is_end ) = follows.take().await;
			if found.is_empty() && sent.elapsed() >= SIGN_OF_LIFE {
				found.push( STILL.to_owned() );
			}
			if !found.is_empty() {
				let new: String =
					found.into_iter().map( |event| format!( "data: {event}\n\n" ) ).collect();
				let taken = timeout( LONGEST_REST , sender.send( new.into() ) ).await;
				if !taken.is_ok_and( |taken| taken.is_ok() ) {
					return;
				}
				sent = Instant::now();
			}
			if is_end {
				return;
			}
			tokio::select! {
				() = follows.wait() => {}
				() = sender.closed() => return ,
			}
		}
	});
	events_of( receiver )
}

/// Takes the message and the piece after it apart.
fn split( mut body: Vec<u8> ) -> Option<( Vec<u8> , Vec<u8> )> {
	let ( length , rest ) = body.split_first_chunk::<LENGTH>()?;
	let length = usize::try_from( u32::from_be_bytes( *length ) ).ok()?;
	let message = rest.get( ..length )?.to_vec();
	// The piece moves to the front, so that it is not in memory twice.
	drop( body.drain( ..LENGTH + length ) );
	Some( ( message , body ) )
}

fn ended() -> Response {
	let mut response = api::failed( Failure::connection_ended() );
	*response.status_mut() = hyper::StatusCode::OK;
	response
}

fn bytes( body: Vec<u8> ) -> Response {
	bytes_held( body , None )
}

fn bytes_held( body: Vec<u8> , held: Option<Held> ) -> Response {
	bytes_of( api::body_of( body , held ) )
}

fn bytes_of( body: Body ) -> Response {
	let mut response = Response::new( body );
	response.headers_mut().insert( CONTENT_TYPE , HeaderValue::from_static( BYTES ) );
	response
}
