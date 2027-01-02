//! The address where running lambdas reach the host. It takes the same requests as
//! the public one, but only with a call key, and nobody is counted.

use std::fs::{ self , Permissions };
use std::io;
use std::net::Ipv4Addr;
use std::os::unix::fs::PermissionsExt as _;
use std::path::Path;
use std::sync::Arc;

use hyper::Request;
use hyper::body::Incoming;
use hyper::http::request::Parts;
use link::{ HOST_PORT , HOST_SOCKET , PLAIN_HOST_PORT , Pass };
use tokio::net::{ TcpListener , UnixListener };
use tokio::sync::Semaphore;

use super::listener::FromRunner;
use super::sealed::plain_events;
use super::{ FOR_LAMBDAS , Response , api , contents , plain , serve };
use crate::encryption::Uuid;
use crate::outside::Outside;
use crate::room::{ Held , Part , Seat , Share };
use crate::wire::{ Beside , Came , Dispatcher , Sent , Site };

/// Where lambdas reach the host.
pub enum ForLambdas {
	/// A port of this machine, for lambdas that run right on it.
	Port( TcpListener ) ,
	/// A socket to which the runner brings what comes from sandboxes.
	Socket( FromRunner ) ,
}

impl ForLambdas {
	/// Listens at any free port. Only this machine can reach it, and only the lambdas are told
	/// where it is.
	///
	/// # Errors
	///
	/// If there is none.
	pub async fn at_port() -> io::Result<Self> {
		Ok( Self::Port( TcpListener::bind( ( Ipv4Addr::LOCALHOST , 0 ) ).await? ) )
	}

	/// Listens at the socket in the folder that the runner shares. What wants to leave the host
	/// goes to `outside`. Only connections with `pass` count. It has to be called inside a runtime.
	///
	/// # Errors
	///
	/// If the folder is not there, or not the host's.
	pub fn at_socket( folder: &Path , pass: Pass , outside: Arc<Outside> ) -> io::Result<Self> {
		let file = folder.join( HOST_SOCKET );
		// One is left if the host was killed.
		if let Err( error ) = fs::remove_file( &file )
			&& error.kind() != io::ErrorKind::NotFound
		{
			return Err( error );
		}
		let listener = UnixListener::bind( &file )?;
		// The runner is in the group of the folder.
		fs::set_permissions( &file , Permissions::from_mode( 0o660 ) )?;
		Ok( Self::Socket( FromRunner { listener , pass , outside } ) )
	}

	/// The whole address that lambdas are told. In a sandbox the same port always leads here, and
	/// `are_processes` says that it is one without a virtual machine.
	///
	/// # Errors
	///
	/// Those of the listener.
	pub fn address( &self , are_processes: bool ) -> io::Result<String> {
		let port = match self {
			Self::Port( listener ) => listener.local_addr()?.port() ,
			Self::Socket( _ ) if are_processes => PLAIN_HOST_PORT ,
			Self::Socket( _ ) => HOST_PORT ,
		};
		Ok( format!( "http://{}:{port}{}" , Ipv4Addr::LOCALHOST , api::PATH ) )
	}
}

/// Answers lambdas until `stop` ends, and then waits for open requests to finish.
pub async fn serve_lambdas(
	listener: ForLambdas ,
	dispatcher: Arc<Dispatcher> ,
	call_size: u64 ,
	stop: impl Future<Output = ()> ,
) {
	let ( turns , part ) = ( Arc::new( Semaphore::new( FOR_LAMBDAS ) ) , Part::default() );
	let answer = move |from: Option<Uuid> , request: Request<Incoming>| {
		let ( dispatcher , turns , part ) =
			( Arc::clone( &dispatcher ) , Arc::clone( &turns ) , part.clone() );
		async move {
			let sent = async |parts: &Parts , body: Vec<u8> , beside: Option<Vec<u8>>| Sent {
				body ,
				beside ,
				bearer: api::bearer( &parts.headers ) ,
				origin: api::text_of( &parts.headers , &hyper::header::ORIGIN ) ,
				idempotency_key: api::text_of( &parts.headers , &api::IDEMPOTENCY_KEY ) ,
				came: Came::FromLambda( from ) ,
				handshake: None ,
				// It is no site, so nothing that names one can be right.
				site: Site::main( String::new() ) ,
				cookie: String::new() ,
				browser: String::new() ,
				visitor: String::new() ,
				take_try: None ,
				part: Some( part.clone() ) ,
				can_follow: false ,
				// One that waits for another lambda or a lock is in nobody's way.
				seat: Seat::of( turns.acquire_owned().await.expect( "it is never closed" ) ) ,
			};
			let path = request.uri().path();
			if contents::is_file( path ) {
				let query = request.uri().query();
				let asked = contents::asked( request.method() , path , query , request.headers() );
				let asked = match asked {
					None => return plain( hyper::StatusCode::METHOD_NOT_ALLOWED ) ,
					Some( Err( failure ) ) => return api::failed( failure ) ,
					Some( Ok( asked ) ) => asked.to_string().into_bytes() ,
				};
				let is_new = request.method() == hyper::Method::POST;
				let ( parts , body ) = request.into_parts();
				let sent = sent( &parts , asked , Some( Vec::new() ) ).await;
				let envelope = api::dispatch( &dispatcher , sent , () ).await;
				return if is_new {
					contents::take( envelope , body , None ).await
				} else {
					contents::send( envelope , &parts.headers , None )
				};
			}
			if path != api::PATH {
				return plain( hyper::StatusCode::NOT_FOUND );
			}
			let limit = async |_: &[ u8 ]| {
				( call_size , Some( Held::within( Share::Known , Some( part.clone() ) ) ) )
			};
			let ( parts , body , held ) =
				match api::take( request , api::JSON , api::Copies::Two , limit ).await {
					Ok( taken ) => taken ,
					Err( response ) => return *response ,
				};
			let sent = Sent { can_follow: true , ..sent( &parts , body , None ).await };
			let mut envelope = api::dispatch( &dispatcher , sent , held ).await;
			let response: Response = match envelope.beside.take() {
				Some( Beside::Follow( follows ) ) => plain_events( *follows ) ,
				_ => api::send( envelope ) ,
			};
			response
		}
	};
	match listener {
		ForLambdas::Port( listener ) => {
			serve( listener , stop , move |_ , request| answer( None , request ) ).await;
		}
		ForLambdas::Socket( listener ) => {
			serve( listener , stop , move |from , request| answer( Some( from ) , request ) ).await;
		}
	}
}
