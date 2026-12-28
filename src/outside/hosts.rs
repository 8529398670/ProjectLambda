//! The sites that a page or a lambda lists as `allowed_hosts`.

use std::net::IpAddr;

use crate::config::is_host_name;

/// How many one page or lambda can list. A page's are in a header of each of its files.
pub const MOST_HOSTS: usize = 50;

/// The ports of a site that is written without one: HTTP and HTTPS.
const USUAL_PORTS: [ u16; 2 ] = [ 80 , 443 ];

/// What stands for every public site, in place of a list.
pub const ANY: &str = "any";

/// None of them, until some are added.
#[ derive( Clone , Debug , Default , PartialEq , Eq ) ]
pub struct Hosts {
	named: Vec<Allowed> ,
	are_any: bool ,
}

#[ derive( Clone , Debug , PartialEq , Eq ) ]
struct Allowed {
	/// In lowercase, and without the `*.` in front.
	name: String ,
	/// Whether it stands for everything below the name, and not for the name itself.
	is_below: bool ,
	/// Without one, the usual ports.
	port: Option<u16> ,
}

impl Hosts {
	/// Every public site.
	#[ must_use ]
	pub fn any() -> Self {
		Self { named: Vec::new() , are_any: true }
	}

	#[ must_use ]
	pub fn are_any( &self ) -> bool {
		self.are_any
	}

	/// Adds one as it is written in a `config.yaml`: `example.com`, `*.example.com` or
	/// `example.com:8443`.
	///
	/// # Errors
	///
	/// With what is wrong, as the end of a sentence about it.
	pub fn add( &mut self , written: &str ) -> Result<() , &'static str> {
		let lower = written.to_ascii_lowercase();
		if lower.contains( '/' ) {
			return Err( "must be only the name of a site, without https:// and without a path" );
		}
		let ( name , port ) = match lower.rsplit_once( ':' ) {
			None => ( &*lower , None ) ,
			Some( ( name , port ) ) => {
				( name , Some( read_port( port ).ok_or( "has a port that is none" )? ) )
			}
		};
		if name.parse::<IpAddr>().is_ok() || lower.starts_with( '[' ) {
			return Err( "is an address. Only the names of sites can be allowed" );
		}
		let ( name , is_below ) = name.strip_prefix( "*." ).map_or( ( name , false ) , |name| ( name , true ) );
		if !is_host_name( name ) {
			return Err( "is not the name of a site, such as api.example.com or *.example.com" );
		}
		if self.named.len() >= MOST_HOSTS {
			return Err( "is one too many. There can be 50" );
		}
		self.named.push( Allowed { name: name.to_owned() , is_below , port } );
		Ok( () )
	}

	/// Adds those of others.
	pub fn join( &mut self , others: &Self ) {
		self.named.extend( others.named.iter().cloned() );
	}

	/// The names, as they are written.
	pub fn names( &self ) -> impl Iterator<Item = String> {
		self.named.iter().map( |allowed| {
			let below = if allowed.is_below { "*." } else { "" };
			let port = allowed.port.map_or_else( String::new , |port| format!( ":{port}" ) );
			format!( "{below}{}{port}" , allowed.name )
		})
	}

	/// Whether a site is among them. The name has to be in lowercase.
	#[ must_use ]
	pub fn have( &self , name: &str , port: u16 ) -> bool {
		if self.are_any {
			return USUAL_PORTS.contains( &port );
		}
		self.named.iter().any( |allowed| {
			let good_name = if allowed.is_below {
				name.strip_suffix( &allowed.name )
					.is_some_and( |rest| rest.len() > 1 && rest.ends_with( '.' ) )
			} else {
				name == allowed.name
			};
			good_name && allowed.port.map_or( USUAL_PORTS.contains( &port ) , |own| own == port )
		})
	}

	/// Writes them as the sources of a page's policy, each with a space in front. Pages come over
	/// HTTPS, so they reach others only that way too.
	#[ must_use ]
	pub fn sources( &self , scheme: &str ) -> String {
		let write = |allowed: &Allowed| {
			let below = if allowed.is_below { "*." } else { "" };
			let port = allowed.port.map_or_else( String::new , |port| format!( ":{port}" ) );
			format!( " {scheme}://{below}{}{port}" , allowed.name )
		};
		self.named.iter().map( write ).collect()
	}

	#[ must_use ]
	pub fn is_empty( &self ) -> bool {
		self.named.is_empty() && !self.are_any
	}
}

/// Reads a port that is written in the usual way.
pub( super ) fn read_port( text: &str ) -> Option<u16> {
	let good = !text.starts_with( '0' ) && text.bytes().all( |byte| byte.is_ascii_digit() );
	good.then( || text.parse().ok() )?
}

#[ cfg( test ) ]
mod tests {
	use super::*;

	fn hosts( all: &[ &str ] ) -> Hosts {
		let mut hosts = Hosts::default();
		all.iter().for_each( |one| hosts.add( one ).unwrap() );
		hosts
	}

	#[ test ]
	fn what_a_list_covers() {
		let list = hosts( &[ "Example.com" , "*.example.org" , "api.example.net:8443" ] );
		for ( name , port , good ) in [
			( "example.com" , 443 , true ) ,
			( "example.com" , 80 , true ) ,
			( "example.com" , 8443 , false ) ,
			( "example.com" , 22 , false ) ,
			( "www.example.com" , 443 , false ) ,
			( "badexample.com" , 443 , false ) ,
			( "example.com.evil.net" , 443 , false ) ,
			( "a.example.org" , 443 , true ) ,
			( "a.b.example.org" , 443 , true ) ,
			( "example.org" , 443 , false ) ,
			( ".example.org" , 443 , false ) ,
			( "badexample.org" , 443 , false ) ,
			( "api.example.net" , 8443 , true ) ,
			( "api.example.net" , 443 , false ) ,
		] {
			assert_eq!( list.have( name , port ) , good , "{name}:{port}" );
		}
		assert!( !Hosts::default().have( "example.com" , 443 ) );
		assert_eq!(
			list.sources( "https" ) ,
			" https://example.com https://*.example.org https://api.example.net:8443"
		);
	}

	#[ test ]
	fn what_cannot_be_listed() {
		for bad in [
			"" ,
			"*" ,
			"*." ,
			"*.com" ,
			"com" ,
			"localhost" ,
			"https://example.com" ,
			"example.com/a" ,
			"example.com:" ,
			"example.com:0" ,
			"example.com:080" ,
			"example.com:+80" ,
			"example.com:70000" ,
			"a.*.com" ,
			"*example.com" ,
			"*.*.example.com" ,
			"example.com." ,
			".example.com" ,
			"127.0.0.1" ,
			"127.1" ,
			"0x7f.1" ,
			"1.2.3.4:80" ,
			"::1" ,
			"[::1]" ,
			"[::1]:80" ,
			"a@example.com" ,
			"example.com; script-src *" ,
			"example.com x.com" ,
			"exämple.com" ,
		] {
			assert!( Hosts::default().add( bad ).is_err() , "took {bad:?}" );
		}
		let mut full = Hosts::default();
		( 0..MOST_HOSTS ).for_each( |number| full.add( &format!( "a{number}.example.com" ) ).unwrap() );
		assert!( full.add( "example.com" ).is_err() );
	}
}
