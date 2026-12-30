//! What belongs to the place the host is in, although it is public: the address of its network,
//! and the IPv6 networks of its machine. A device at home can have an address in those. A lambda
//! that can reach any public site waits until this is known.

use std::fs;
use std::io;
use std::net::IpAddr;
use std::path::Path;
use std::process::Stdio;
use std::sync::{ Arc , Condvar , Mutex , MutexGuard , PoisonError };
use std::thread;
use std::time::{ Duration , Instant };

use anyhow::{ Context as _ , Result , ensure };

use crate::config::Network;
use crate::curl;
use crate::log;

/// The file in the data folder with the networks of the machine. `docker/run.sh` writes it.
const NETWORKS: &str = "networks";

/// How often the address is asked for, and how soon again if there was no answer.
const EVERY: Duration = Duration::from_secs( 60 * 60 );
const AGAIN: Duration = Duration::from_secs( 60 );

/// In seconds.
const PATIENCE: &str = "20";

/// How much of an address says which network at home it is in, for IPv6.
const HOME_BITS: u32 = 64;

/// How many calls can reach any public site at a time, and how long another one waits.
const MOST_CALLS: usize = 2;
const LONGEST_WAIT: Duration = Duration::from_secs( 5 );

/// What one of them can load, in bytes, and how many connections it can have.
pub const MOST_LOADED: u64 = 4_000_000_000;
pub const MOST_CONNECTIONS: usize = 20;

/// What is at home.
#[ derive( Default ) ]
pub struct Home {
	state: Mutex<State> ,
	calls: Mutex<usize> ,
	left: Condvar ,
}

#[ derive( Default ) ]
struct State {
	/// Whether the address of the network is known.
	is_known: bool ,
	address: Vec<Network> ,
	machine: Vec<Network> ,
}

impl Home {
	/// One that is known already.
	#[ cfg( test ) ]
	pub( crate ) fn at( address: &str ) -> Arc<Self> {
		let home = Self::default();
		home.found( &[ address.parse().unwrap() ] );
		Arc::new( home )
	}

	/// Makes it one that is not known.
	#[ cfg( test ) ]
	pub( crate ) fn forget( &self ) {
		self.found( &[] );
	}

	/// Looks where the host is, now and once an hour, until nobody has this any more.
	///
	/// # Errors
	///
	/// If there can be no thread.
	pub fn watch( self: &Arc<Self> , data_dir: &Path , asks: String ) -> io::Result<()> {
		let ( weak , file ) = ( Arc::downgrade( self ) , data_dir.join( NETWORKS ) );
		let work = move || {
			let mut is_told = false;
			while let Some( home ) = weak.upgrade() {
				let wait = home.look( &file , &asks , &mut is_told );
				drop( home );
				thread::sleep( wait );
			}
		};
		thread::Builder::new().name( "home".to_owned() ).spawn( work ).map( drop )
	}

	fn look( &self , file: &Path , asks: &str , is_told: &mut bool ) -> Duration {
		match fs::read_to_string( file ) {
			Ok( text ) => self.lock().machine = read_networks( &text ) ,
			// Only Docker writes it.
			Err( error ) if error.kind() == io::ErrorKind::NotFound => {}
			Err( error ) => log!( "[outside] {} cannot be read: {error}" , file.display() ) ,
		}
		match ask( asks ) {
			Ok( found ) => {
				self.found( &found );
				EVERY
			}
			Err( error ) => {
				// What it knew counts until there is something newer.
				if !self.is_known() && !std::mem::replace( is_told , true ) {
					log!( "[outside] the public address of the host is not known: {error:#}" );
				}
				AGAIN
			}
		}
	}

	fn found( &self , addresses: &[ IpAddr ] ) {
		let mut state = self.lock();
		let is_answered =
			|four: bool| addresses.iter().any( |one| one.to_canonical().is_ipv4() == four );
		// One kind can give no answer for a while, and it is still at home.
		state.address.retain( |one| !addresses.is_empty() && !is_answered( one.is_ipv4() ) );
		state.address.extend( addresses.iter().filter_map( |one| network_of( *one ) ) );
		state.is_known = !state.address.is_empty();
	}

	/// Whether the host knows its own address, which it takes to let a lambda out everywhere.
	#[ must_use ]
	pub fn is_known( &self ) -> bool {
		self.lock().is_known
	}

	/// Whether an address belongs to it.
	#[ must_use ]
	pub fn has( &self , address: IpAddr ) -> bool {
		let ( state , address ) = ( self.lock() , address.to_canonical() );
		state.address.iter().chain( &state.machine ).any( |one| one.contains( address ) )
	}

	/// Waits a moment for one of the places of those calls that reach every site.
	pub( crate ) fn enter( self: &Arc<Self> ) -> Option<Place> {
		let ends = Instant::now() + LONGEST_WAIT;
		let mut calls = self.calls.lock().unwrap_or_else( PoisonError::into_inner );
		while *calls >= MOST_CALLS {
			let left = ends.saturating_duration_since( Instant::now() );
			if left.is_zero() {
				return None;
			}
			calls =
				self.left.wait_timeout( calls , left ).unwrap_or_else( PoisonError::into_inner ).0;
		}
		*calls += 1;
		Some( Place( Arc::clone( self ) ) )
	}

	fn lock( &self ) -> MutexGuard<'_ , State> {
		self.state.lock().unwrap_or_else( PoisonError::into_inner )
	}
}

/// The place of one call, until this is dropped.
pub( crate ) struct Place( Arc<Home> );

impl Drop for Place {
	fn drop( &mut self ) {
		*self.0.calls.lock().unwrap_or_else( PoisonError::into_inner ) -= 1;
		self.0.left.notify_one();
	}
}

/// The address itself, or for IPv6 the network at home that it is in.
fn network_of( address: IpAddr ) -> Option<Network> {
	let address = address.to_canonical();
	let bits = if address.is_ipv4() { 32 } else { HOME_BITS };
	format!( "{address}/{bits}" ).parse().ok()
}

/// Reads what the machine has, one address with its size on each line.
fn read_networks( text: &str ) -> Vec<Network> {
	text.lines().filter_map( |line| line.trim().parse().ok() ).collect()
}

/// Asks a server outside from which addresses the host comes. Each kind of address is asked for
/// by itself, and one of them is enough, because the other can be missing.
fn ask( asks: &str ) -> Result<Vec<IpAddr>> {
	let mut found = Vec::new();
	let mut wrong = None;
	for kind in [ "--ipv4" , "--ipv6" ] {
		match ask_with( asks , kind ) {
			Ok( address ) => found.push( address ) ,
			Err( error ) => wrong = Some( error ) ,
		}
	}
	match wrong {
		Some( wrong ) if found.is_empty() => Err( wrong ) ,
		_ => Ok( found ) ,
	}
}

fn ask_with( asks: &str , kind: &str ) -> Result<IpAddr> {
	let answer = curl::command( PATIENCE )
		.args( [ "--fail" , kind ] )
		.args( [ "--noproxy" , "*" , "--max-redirs" , "0" , "--max-filesize" , "10000" ] )
		.args( [ "--proto" , "=https,http" , "--" , asks ] )
		.stdin( Stdio::null() )
		.stderr( Stdio::null() )
		.output()
		.context( "curl" )?;
	ensure!( answer.status.success() , "{asks} gave no answer" );
	let text = String::from_utf8_lossy( &answer.stdout );
	address_in( &text ).with_context( || format!( "{asks} did not say from where it was asked" ) )
}

/// Finds the line with the address.
fn address_in( text: &str ) -> Option<IpAddr> {
	text.lines().find_map( |line| line.strip_prefix( "ip=" ) )?.trim().parse().ok()
}

#[ cfg( test ) ]
mod tests {
	use super::*;

	#[ test ]
	fn what_is_at_home() {
		let home = Home::default();
		assert!( !home.is_known() );
		home.found( &[ "93.184.216.34".parse().unwrap() , "2606:4700:1:2:3::4".parse().unwrap() ] );
		home.lock().machine = read_networks( "192.168.1.5/24\nnothing\n2001:470:9:8::1/64\n\n" );
		assert!( home.is_known() );
		for ( address , is_home ) in [
			( "93.184.216.34" , true ) ,
			( "::ffff:93.184.216.34" , true ) ,
			( "93.184.216.35" , false ) ,
			( "2606:4700:1:2:ffff::" , true ) ,
			( "2606:4700:1:3::" , false ) ,
			( "2001:470:9:8:7::" , true ) ,
			( "2001:470:9:9::" , false ) ,
			( "192.168.1.77" , true ) ,
		] {
			assert_eq!( home.has( address.parse().unwrap() ) , is_home , "{address}" );
		}
	}

	#[ test ]
	fn one_kind_without_an_answer() {
		let home = Home::default();
		let all = [ "93.184.216.34" , "2606:4700:1:2:3::4" , "93.184.216.99" ];
		let all = all.map( |one| one.parse::<IpAddr>().unwrap() );
		let is_home = || all.map( |one| home.has( one ) );
		home.found( &all[ ..2 ] );
		home.found( &all[ ..1 ] );
		assert_eq!( is_home() , [ true , true , false ] );
		home.found( &all[ 1.. ] );
		assert_eq!( is_home() , [ false , true , true ] );
	}

	#[ test ]
	fn the_answer_with_the_address() {
		let text = "fl=1\nh=one.one.one.one\nip=203.0.113.9\nts=1\n";
		assert_eq!( address_in( text ) , Some( "203.0.113.9".parse().unwrap() ) );
		for wrong in [ "" , "ip=" , "ip=me" , "<html>ip=1.1.1.1</html>" ] {
			assert_eq!( address_in( wrong ) , None , "{wrong}" );
		}
	}

	#[ test ]
	fn two_at_a_time() {
		let home = Arc::new( Home::default() );
		let ( one , two ) = ( home.enter().unwrap() , home.enter().unwrap() );
		let waits = {
			let home = Arc::clone( &home );
			thread::spawn( move || home.enter().is_some() )
		};
		drop( one );
		assert!( waits.join().unwrap() );
		drop( two );
		assert_eq!( *home.calls.lock().unwrap() , 0 );
	}
}
