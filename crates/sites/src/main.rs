//! Hands out the public sites, which are finished files. It has one folder, which it only reads,
//! and no way to the host or to anywhere else. The host writes that folder in `src/sites/`.

mod answer;
mod limits;
mod list;
mod patient;
mod server;
mod wall;

use std::io::{ Read as _ , Write as _ };
use std::net::{ Ipv4Addr , TcpListener , TcpStream };
use std::path::PathBuf;
use std::time::Duration;

use anyhow::{ Context as _ , Result , bail , ensure };

use self::server::Settings;

const USAGE: &str = "sites serve <folder> <address> <port> <bytes a second> <requests a minute>\n\
	sites health <port>";

fn main() -> Result<()> {
	let words: Vec<String> = std::env::args().skip( 1 ).collect();
	match words.iter().map( String::as_str ).collect::<Vec<_>>()[ .. ] {
		[ "serve" , folder , address , port , speed , requests ] => {
			let address: Ipv4Addr = address.parse().context( "the address" )?;
			let settings = Settings {
				folder: PathBuf::from( folder ) ,
				speed: speed.parse().context( "the bytes a second" )? ,
				requests: requests.parse().context( "the requests a minute" )? ,
			};
			ensure!( settings.speed > 0 && settings.requests > 0 , "{USAGE}" );
			let port: u16 = port.parse().context( "the port" )?;
			let listener = TcpListener::bind( ( address , port ) ).context( "the port" )?;
			listener.set_nonblocking( true )?;
			// Before there is a second thread, so that it is around all of them.
			let is_walled = wall::around( &settings.folder )?;
			println!( "[start] port {port}{}" , if is_walled { "" } else { ", without a wall" } );
			tokio::runtime::Builder::new_multi_thread()
				.worker_threads( 2 )
				.enable_all()
				.build()?
				.block_on( server::serve( listener , settings ) )
		}
		[ "health" , port ] => health( port.parse().context( "the port" )? ) ,
		_ => bail!( "{USAGE}" ) ,
	}
}

/// Asks for a site that there is not. A plain 404 says that all is well.
fn health( port: u16 ) -> Result<()> {
	let mut stream = TcpStream::connect( ( Ipv4Addr::LOCALHOST , port ) )?;
	stream.set_read_timeout( Some( Duration::from_secs( 3 ) ) )?;
	stream.write_all( b"GET / HTTP/1.1\r\nHost: health.invalid\r\nConnection: close\r\n\r\n" )?;
	let mut answer = [ 0; 12 ];
	stream.read_exact( &mut answer )?;
	ensure!( &answer == b"HTTP/1.1 404" , "it does not answer as it should" );
	Ok( () )
}
