//! The two addresses on 127.0.0.1 that lead out of the machine: one to the host,
//! and one to the proxy. Both go through the vsock device.

use std::io::{ self , copy };
use std::net::{ Ipv4Addr , Shutdown , TcpListener , TcpStream };
use std::sync::mpsc::sync_channel;
use std::thread;

use crate::sys;

/// How many connections one door has at the same time. Others wait.
const AT_ONCE: usize = 64;

pub fn open( ports: &[ u16 ] ) -> io::Result<()> {
	for port in ports.iter().copied() {
		let listener = TcpListener::bind( ( Ipv4Addr::LOCALHOST , port ) )?;
		thread::spawn( move || {
			let ( take , give ) = sync_channel( AT_ONCE );
			let give = std::sync::Arc::new( std::sync::Mutex::new( give ) );
			for inside in listener.incoming().flatten() {
				if take.send( () ).is_err() {
					return;
				}
				let give = std::sync::Arc::clone( &give );
				thread::spawn( move || {
					let _ = pass_on( &inside , port );
					let _ = give.lock().map( |give| give.recv() );
				} );
			}
		} );
	}
	Ok( () )
}

/// Passes bytes on until one of the two sides has ended.
fn pass_on( inside: &TcpStream , port: u16 ) -> io::Result<()> {
	let outside = sys::connect( port.into() )?;
	inside.set_nodelay( true )?;
	let close = || {
		let _ = inside.shutdown( Shutdown::Both );
		let _ = outside.shutdown( Shutdown::Both );
	};
	thread::scope( |both| {
		both.spawn( || {
			let _ = copy( &mut &*inside , &mut &outside );
			close();
		} );
		let _ = copy( &mut &outside , &mut &*inside );
		close();
	} );
	Ok( () )
}
