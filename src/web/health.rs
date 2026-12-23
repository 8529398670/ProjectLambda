use std::io::{ Read as _ , Write as _ };
use std::net::{ Ipv4Addr , TcpStream };
use std::time::Duration;

use anyhow::{ Result , bail };

/// Answers "ok" when the host is up. It only listens once everything it needs is
/// open, so answering at all is the check.
pub const PATH: &str = "/_host/health";

/// Asks the host on this machine whether it is up. It is the container's health
/// check, so the image needs no HTTP client.
///
/// # Errors
///
/// If it is not.
pub fn check_health( port: u16 ) -> Result<()> {
     let patience = Duration::from_secs( 2 );
     let mut stream = TcpStream::connect_timeout( &( Ipv4Addr::LOCALHOST , port ).into() , patience )?;
     stream.set_read_timeout( Some( patience ) )?;
     stream.set_write_timeout( Some( patience ) )?;
     write!( stream , "GET {PATH} HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n" )?;
     let mut answer = String::new();
     stream.take( 4096 ).read_to_string( &mut answer )?;
     if !answer.starts_with( "HTTP/1.1 200 " ) || !answer.ends_with( "\r\n\r\nok" ) {
          bail!( "something else answered on port {port}, or the host is not well" );
     }
     Ok( () )
}
