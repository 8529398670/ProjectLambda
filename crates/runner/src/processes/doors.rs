//! The two ports of 127.0.0.1 where lambdas find the host and the proxy. All sandboxes share
//! them, and the kernel says which user a connection is from.

use std::io;
use std::net::{ Ipv4Addr , SocketAddr };
use std::path::{ Path , PathBuf };
use std::sync::Arc;
use std::time::Duration;

use anyhow::{ Context as _ , Result , ensure };
use link::{ Arrived , Door , HOST_SOCKET , PLAIN_HOST_PORT , PLAIN_OUTSIDE_PORT };
use tokio::io::{ AsyncWriteExt as _ , copy_bidirectional };
use tokio::net::{ TcpListener , TcpStream , UnixStream };
use tokio::time::sleep;

use super::Processes;

pub( super ) async fn open( all: &Arc<Processes> , link: &Path ) -> Result<()> {
	for ( port , door ) in [ ( PLAIN_HOST_PORT , Door::Host ) , ( PLAIN_OUTSIDE_PORT , Door::Outside ) ] {
		let listener = TcpListener::bind( ( Ipv4Addr::LOCALHOST , port ) )
			.await
			.with_context( || format!( "the port {port} for lambdas" ) )?;
		tokio::spawn( serve( Arc::clone( all ) , listener , port , door , link.join( HOST_SOCKET ) ) );
	}
	Ok( () )
}

async fn serve( all: Arc<Processes> , listener: TcpListener , port: u16 , door: Door , host: PathBuf ) {
	loop {
		let Ok( ( connection , from ) ) = listener.accept().await else {
			sleep( Duration::from_millis( 100 ) ).await;
			continue;
		};
		let ( all , host ) = ( Arc::clone( &all ) , host.clone() );
		tokio::spawn( async move {
			// Whoever is no lambda just sees that it is closed.
			let _ = pass_on( &all , connection , ( from , port ) , door , &host ).await;
		} );
	}
}

async fn pass_on(
	all: &Processes ,
	mut connection: TcpStream ,
	( from , port ): ( SocketAddr , u16 ) ,
	door: Door ,
	host: &Path ,
) -> Result<()> {
	connection.set_nodelay( true )?;
	// Another address of this machine could have the port of someone else.
	ensure!( from.ip() == Ipv4Addr::LOCALHOST , "it is from {from}" );
	let user = user_of( from.port() , port )?.context( "nobody has this connection" )?;
	let mut from = all.owner_of( user ).context( "it is from no sandbox" )?;
	let _place = from.connections.acquire().await?;
	let line = Arrived { from: from.id.clone() , to: door , pass: from.pass.clone() };
	let mut line = serde_json::to_vec( &line )?;
	line.push( b'\n' );
	let mut host = UnixStream::connect( host ).await?;
	host.write_all( &line ).await?;
	tokio::select! {
		_ = copy_bidirectional( &mut connection , &mut host ) => {}
		_ = from.gone.changed() => {}
	}
	Ok( () )
}

/// The user of the process that connected from one port of this machine to another.
fn user_of( from: u16 , to: u16 ) -> io::Result<Option<u32>> {
	// A program can use an IPv6 socket for an IPv4 address.
	for file in [ "/proc/net/tcp" , "/proc/net/tcp6" ] {
		match std::fs::read_to_string( file ) {
			Ok( text ) => {
				if let Some( user ) = find( &text , from , to ) {
					return Ok( Some( user ) );
				}
			}
			Err( error ) if error.kind() == io::ErrorKind::NotFound => {}
			Err( error ) => return Err( error ) ,
		}
	}
	Ok( None )
}

/// Reads such a file of the kernel: each line has the number of the line, both addresses, the
/// state, three about waiting, and the user.
fn find( text: &str , from: u16 , to: u16 ) -> Option<u32> {
	/// The end of 127.0.0.1, as an IPv4 address and in an IPv6 one.
	const HERE: &str = "0100007F";
	/// Both sides are there.
	const ESTABLISHED: &str = "01";
	/// The other side has closed, or this one has sent all it had.
	const CLOSING: [ &str; 3 ] = [ "04" , "05" , "08" ];
	let is = |address: &str , port: u16| {
		address.split_once( ':' ).is_some_and( |( address , at )| {
			address.ends_with( HERE ) && u16::from_str_radix( at , 16 ) == Ok( port )
		} )
	};
	text.lines().skip( 1 ).find_map( |line| {
		let words: Vec<_> = line.split_whitespace().take( 8 ).collect();
		let [ _ , own , other , state , _ , _ , _ , user ] = words[ .. ] else { return None };
		let is_open = state == ESTABLISHED || CLOSING.contains( &state );
		( is_open && is( own , from ) && is( other , to ) ).then( || user.parse().ok() )?
	} )
}

#[ cfg( test ) ]
mod tests {
	use super::*;

	#[ test ]
	fn the_user_is_that_of_the_other_side() {
		let text = "  sl  local_address rem_address   st tx_queue rx_queue tr tm->when retrnsmt   uid\n\
			\x20  0: 0100007F:43D3 0100007F:9C40 01 00000000:00000000 00:00000000 00000000     0        0 1 1\n\
			\x20  1: 0100007F:9C40 0100007F:43D3 01 00000000:00000000 00:00000000 00000000 20007        0 2 1\n\
			\x20  2: 0100007F:9C41 0100007F:43D3 06 00000000:00000000 00:00000000 00000000     0        0 0 3\n";
		assert_eq!( find( text , 0x9C40 , 0x43D3 ) , Some( 20007 ) );
		// It is over, and has no user any more.
		assert_eq!( find( text , 0x9C41 , 0x43D3 ) , None );
		assert_eq!( find( text , 0x9C40 , 0x43D4 ) , None );
		let six = "x\n 0: 0000000000000000FFFF00000100007F:9C40 0000000000000000FFFF00000100007F:43D3 01 \
			00000000:00000000 00:00000000 00000000 20009 0 1 1\n";
		assert_eq!( find( six , 0x9C40 , 0x43D3 ) , Some( 20009 ) );
	}
}
