//! The only way out of a sandbox: a proxy that lets each lambda reach the sites it lists, and
//! nothing on the local network. It takes HTTP, HTTPS and WebSocket.

mod addresses;
mod any;
mod exits;
mod hello;
mod hosts;
mod meter;
mod proxy;
#[ cfg( test ) ]
pub( crate ) mod tests;

use std::io;
use std::net::{ IpAddr , SocketAddr , ToSocketAddrs as _ };
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use hyper::StatusCode;
use tokio::net::TcpStream;
use tokio::sync::Semaphore;
use tokio::task::spawn_blocking;
use tokio::time::timeout;

pub( crate ) use self::addresses::is_public;
pub use self::any::Home;
#[ cfg( test ) ]
use self::any::MOST_CONNECTIONS;
pub( crate ) use self::any::Place;
pub use self::exits::{ Exit , Exits , Tell , Whose };
pub( crate ) use self::hosts::ANY;
pub use self::hosts::Hosts;
use self::proxy::Refusal;
use crate::config::Network;

/// How many names are looked up at the same time. Each has a thread.
pub const MOST_LOOKUPS: usize = 16;

/// How many connections all sandboxes have together. Each takes two of the files that the host
/// can have open, which are 1024 in most containers.
const MOST_OPEN: usize = 256;

/// How long looking up a name can take, and how long connecting to one address of it.
const LOOKUP_WAIT: Duration = Duration::from_secs( 10 );
const CONNECT_WAIT: Duration = Duration::from_secs( 5 );

/// How many addresses of one name are tried.
const MOST_ADDRESSES: usize = 4;

type Soon<T> = Pin<Box<dyn Future<Output = io::Result<T>> + Send>>;

/// How the proxy finds and reaches other machines.
pub trait Ways: Send + Sync {
	fn look_up( &self , name: &str ) -> Soon<Vec<IpAddr>>;
	fn connect( &self , to: SocketAddr ) -> Soon<TcpStream>;
}

/// Those of the machine that the host is on.
struct Real {
	turns: Arc<Semaphore> ,
}

impl Ways for Real {
	fn look_up( &self , name: &str ) -> Soon<Vec<IpAddr>> {
		let ( name , turns ) = ( name.to_owned() , Arc::clone( &self.turns ) );
		Box::pin( async move {
			let turn = turns.acquire_owned().await.map_err( io::Error::other )?;
			let look = move || {
				// It goes on after nobody waits any more, and has its thread until then.
				let _turn = turn;
				let found = ( name.as_str() , 0 ).to_socket_addrs()?;
				Ok( found.map( |found| found.ip() ).collect() )
			};
			spawn_blocking( look ).await?
		})
	}

	fn connect( &self , to: SocketAddr ) -> Soon<TcpStream> {
		Box::pin( TcpStream::connect( to ) )
	}
}

/// The proxy.
pub struct Outside {
	exits: Arc<Exits> ,
	/// Addresses that are not public and still allowed.
	private: Vec<Network> ,
	/// Addresses that are public, but belong to where the host is.
	home: Arc<Home> ,
	ways: Arc<dyn Ways> ,
	open: Arc<Semaphore> ,
}

/// A site that somebody wants to reach.
#[ derive( Clone , Debug , PartialEq , Eq ) ]
struct Target {
	/// In lowercase.
	name: String ,
	port: u16 ,
}

impl Outside {
	#[ must_use ]
	pub fn new( exits: Arc<Exits> , private: Vec<Network> , home: Arc<Home> ) -> Arc<Self> {
		let turns = Arc::new( Semaphore::new( MOST_LOOKUPS ) );
		Self::with_ways( exits , private , home , Arc::new( Real { turns } ) )
	}

	pub( crate ) fn with_ways(
		exits: Arc<Exits> ,
		private: Vec<Network> ,
		home: Arc<Home> ,
		ways: Arc<dyn Ways> ,
	) -> Arc<Self> {
		let open = Arc::new( Semaphore::new( MOST_OPEN ) );
		Arc::new( Self { exits , private , home , ways , open } )
	}

	/// Connects to a site that is allowed. It goes to an address that was checked, and the name
	/// is not looked up again.
	async fn connect( &self , target: &Target ) -> Result<TcpStream , Refusal> {
		let Target { name , port } = target;
		let failed = |what: &str| Refusal::new( StatusCode::BAD_GATEWAY , format!( "{name} {what}" ) );
		let found = timeout( LOOKUP_WAIT , self.ways.look_up( name ) ).await;
		let Ok( Ok( found ) ) = found else { return Err( failed( "was not found" ) ) };
		if found.is_empty() {
			return Err( failed( "was not found" ) );
		}
		let is_public = found.iter().any( |one| addresses::is_public( one.to_canonical() ) );
		let good: Vec<_> =
			found.into_iter().filter( |address| self.is_allowed( *address ) ).collect();
		if good.is_empty() {
			let what = if is_public {
				"an address that belongs to where the host is"
			} else {
				"a private address"
			};
			return Err( Refusal::told( format!(
				"site_not_allowed: {name} has {what}, and sandboxes.private_addresses of the host \
				 does not list it"
			)));
		}
		for address in good.into_iter().take( MOST_ADDRESSES ) {
			let connecting = self.ways.connect( ( address , *port ).into() );
			if let Ok( Ok( stream ) ) = timeout( CONNECT_WAIT , connecting ).await {
				// It only makes answers faster, so it does not matter if it fails.
				let _ = stream.set_nodelay( true );
				return Ok( stream );
			}
		}
		Err( failed( "cannot be reached" ) )
	}

	fn is_allowed( &self , address: IpAddr ) -> bool {
		let address = address.to_canonical();
		addresses::is_public( address ) && !self.home.has( address )
			|| self.private.iter().any( |one| one.contains( address ) )
	}
}
