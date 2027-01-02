//! The part of WASI preview 1 that a lambda has: stdin, stdout, stderr, clocks, sleep and
//! randomness. Every other function of it is there and answers with an error.

use std::thread;
use std::time::{ Duration , Instant , SystemTime , UNIX_EPOCH };

use anyhow::Result;
use link::frame::Kind;
use wasmtime::{ Caller , Linker , Module , Val , ValType };

use crate::answers::Ended;
use crate::calls::{ bytes_at , put };
use crate::program::Guest;

const WASI: &str = "wasi_snapshot_preview1";

/// The numbers of the errors, as WASI has them.
const DONE: i32 = 0;
const NO_FILE: i32 = 8;
const NOT_RIGHT: i32 = 28;
const NOT_THERE: i32 = 52;
const NO_SEEKING: i32 = 70;

/// How much one read or write moves at most. The program does another one for the rest.
const MOST: usize = 1024 * 1024;

/// The most pieces of memory in one read or write, and the most things to wait for at once.
const MOST_PIECES: u32 = 1024;

/// The longest that a sleep goes on without looking whether the lambda should stop.
const LOOKS: Duration = Duration::from_millis( 50 );

type Guests<'a> = Caller<'a , Guest>;

fn number( caller: &mut Guests , ptr: u32 ) -> Result<u32 , Ended> {
	let bytes = bytes_at( caller , ptr , 4 )?;
	Ok( u32::from_le_bytes( bytes.try_into().unwrap_or_default() ) )
}

fn long( caller: &mut Guests , ptr: u32 ) -> Result<u64 , Ended> {
	let bytes = bytes_at( caller , ptr , 8 )?;
	Ok( u64::from_le_bytes( bytes.try_into().unwrap_or_default() ) )
}

/// The next place after this one. One past the end of all numbers is refused like any other.
fn after( ptr: u32 , by: u32 ) -> u32 {
	ptr.saturating_add( by )
}

/// The pieces of memory that a read or a write names.
fn pieces( caller: &mut Guests , list: u32 , count: u32 ) -> Result<Option<Vec<( u32 , u32 )>> , Ended> {
	if count > MOST_PIECES {
		return Ok( None );
	}
	let mut all = Vec::new();
	for at in 0..count {
		let place = after( list , at * 8 );
		all.push( ( number( caller , place )? , number( caller , after( place , 4 ) )? ) );
	}
	Ok( Some( all ) )
}

fn fd_read( mut caller: Guests , fd: i32 , list: u32 , count: u32 , size: u32 ) -> wasmtime::Result<i32> {
	if fd != 0 {
		return Ok( NO_FILE );
	}
	let Some( all ) = pieces( &mut caller , list , count )? else { return Ok( NOT_RIGHT ) };
	let most = all.iter().map( |( _ , len )| *len as usize ).sum::<usize>().min( MOST );
	let bytes = if most == 0 { Vec::new() } else { caller.data().input.read( most )? };
	let mut rest = bytes.as_slice();
	for ( ptr , len ) in all {
		let ( part , after ) = rest.split_at( rest.len().min( len as usize ) );
		put( &mut caller , ptr , part )?;
		rest = after;
	}
	put( &mut caller , size , &u32::try_from( bytes.len() )?.to_le_bytes() )?;
	Ok( DONE )
}

fn fd_write(
	mut caller: Guests ,
	fd: i32 ,
	list: u32 ,
	count: u32 ,
	size: u32 ,
) -> wasmtime::Result<i32> {
	let kind = match fd {
		1 => Kind::Stdout ,
		2 => Kind::Stderr ,
		_ => return Ok( NO_FILE ) ,
	};
	let Some( all ) = pieces( &mut caller , list , count )? else { return Ok( NOT_RIGHT ) };
	let mut bytes = Vec::new();
	for ( ptr , len ) in all {
		let part = bytes_at( &mut caller , ptr , len )?;
		bytes.extend_from_slice( &part[ ..part.len().min( MOST - bytes.len() ) ] );
	}
	if !bytes.is_empty() {
		let guest = caller.data_mut();
		guest.has_said |= kind == Kind::Stderr;
		// Without the host nobody reads it.
		guest.to_host.send( kind , &bytes ).map_err( |_| Ended::Stopped )?;
	}
	put( &mut caller , size , &u32::try_from( bytes.len() )?.to_le_bytes() )?;
	Ok( DONE )
}

/// Says that the three are streams, which is all that a program asks for.
fn fd_fdstat_get( mut caller: Guests , fd: i32 , to: u32 ) -> wasmtime::Result<i32> {
	if !( 0..=2 ).contains( &fd ) {
		return Ok( NO_FILE );
	}
	let mut stat = [ 0u8; 24 ];
	// A character device, as a terminal is, would make programs write line by line.
	stat[ 0 ] = 6;
	// The rights to read and to write.
	stat[ 8 ] = if fd == 0 { 2 } else { 64 };
	put( &mut caller , to , &stat )?;
	Ok( DONE )
}

/// The time of a clock, in nanoseconds.
fn now( caller: &Guests , clock: i32 ) -> Option<u64> {
	let time = match clock {
		0 => SystemTime::now().duration_since( UNIX_EPOCH ).unwrap_or_default() ,
		1..=3 => caller.data().born.elapsed() ,
		_ => return None ,
	};
	Some( u64::try_from( time.as_nanos() ).unwrap_or( u64::MAX ) )
}

fn clock_time_get( mut caller: Guests , clock: i32 , _: u64 , to: u32 ) -> wasmtime::Result<i32> {
	let Some( time ) = now( &caller , clock ) else { return Ok( NOT_RIGHT ) };
	put( &mut caller , to , &time.to_le_bytes() )?;
	Ok( DONE )
}

fn clock_res_get( mut caller: Guests , clock: i32 , to: u32 ) -> wasmtime::Result<i32> {
	if !( 0..=3 ).contains( &clock ) {
		return Ok( NOT_RIGHT );
	}
	put( &mut caller , to , &1_000u64.to_le_bytes() )?;
	Ok( DONE )
}

fn random_get( mut caller: Guests , ptr: u32 , len: u32 ) -> wasmtime::Result<i32> {
	// Before any room is made for it.
	bytes_at( &mut caller , ptr , len )?;
	let mut part = [ 0; 4096 ];
	let mut done = 0;
	while done < len {
		let count = ( len - done ).min( 4096 );
		let part = &mut part[ ..count as usize ];
		getrandom::fill( part ).map_err( |error| Ended::Wrong( format!( "no randomness: {error}" ) ) )?;
		put( &mut caller , ptr + done , part )?;
		done += count;
	}
	Ok( DONE )
}

/// Waits until one of several things happens. A sleep is one with a clock. Reading and writing are
/// always said to be possible, as the functions for them wait by themselves.
fn poll_oneoff(
	mut caller: Guests ,
	list: u32 ,
	events: u32 ,
	count: u32 ,
	size: u32 ,
) -> wasmtime::Result<i32> {
	if count == 0 || count > MOST_PIECES {
		return Ok( NOT_RIGHT );
	}
	// Each has its name, its kind, and until when it waits if it is a clock.
	let mut all = Vec::new();
	for at in 0..count {
		let place = after( list , at * 48 );
		let name = long( &mut caller , place )?;
		let kind = bytes_at( &mut caller , after( place , 8 ) , 1 )?[ 0 ];
		let wait = if kind == 0 {
			let clock = number( &mut caller , after( place , 16 ) )? as i32;
			let time = long( &mut caller , after( place , 24 ) )?;
			let is_absolute = bytes_at( &mut caller , after( place , 40 ) , 1 )?[ 0 ] & 1 == 1;
			let Some( now ) = now( &caller , clock ) else { return Ok( NOT_RIGHT ) };
			if is_absolute { time.saturating_sub( now ) } else { time }
		} else {
			0
		};
		all.push( ( name , kind , wait ) );
	}
	let least = all.iter().map( |( _ , _ , wait )| *wait ).min().unwrap_or( 0 );
	let ( begun , wait ) = ( Instant::now() , Duration::from_nanos( least ) );
	while let Some( left ) = wait.checked_sub( begun.elapsed() ).filter( |left| !left.is_zero() ) {
		if caller.data().clock.is_stopped() {
			return Err( Ended::Stopped.into() );
		}
		thread::sleep( left.min( LOOKS ) );
	}
	let mut happened = 0;
	for ( name , kind , _ ) in all.iter().filter( |( _ , _ , wait )| *wait <= least ) {
		let mut event = [ 0u8; 32 ];
		event[ ..8 ].copy_from_slice( &name.to_le_bytes() );
		event[ 10 ] = *kind;
		// How much can be read or written.
		event[ 16 ] = u8::from( *kind != 0 );
		put( &mut caller , after( events , happened * 32 ) , &event )?;
		happened += 1;
	}
	put( &mut caller , size , &happened.to_le_bytes() )?;
	Ok( DONE )
}

/// Writes the count and the size of a list. That of the words has only a name, and that of the
/// variables nothing.
fn sizes( mut caller: Guests , count: u32 , size: u32 , all: &[ u8 ] ) -> wasmtime::Result<i32> {
	put( &mut caller , count , &u32::from( !all.is_empty() ).to_le_bytes() )?;
	put( &mut caller , size , &u32::try_from( all.len() )?.to_le_bytes() )?;
	Ok( DONE )
}

const NAME: &[ u8 ] = b"main\0";

fn args_get( mut caller: Guests , list: u32 , to: u32 ) -> wasmtime::Result<i32> {
	put( &mut caller , list , &to.to_le_bytes() )?;
	put( &mut caller , to , NAME )?;
	Ok( DONE )
}

fn is_open( fd: i32 ) -> bool {
	( 0..=2 ).contains( &fd )
}

pub fn link( linker: &mut Linker<Guest> ) -> Result<()> {
	linker
		.func_wrap( WASI , "fd_read" , fd_read )?
		.func_wrap( WASI , "fd_write" , fd_write )?
		.func_wrap( WASI , "fd_fdstat_get" , fd_fdstat_get )?
		.func_wrap( WASI , "fd_close" , |fd: i32| if is_open( fd ) { DONE } else { NO_FILE } )?
		.func_wrap(
			WASI ,
			"fd_seek" ,
			|fd: i32 , _: i64 , _: i32 , _: u32| {
				if is_open( fd ) { NO_SEEKING } else { NO_FILE }
			} ,
		)?
		// A program asks for the first folder that it was given, and there is none.
		.func_wrap( WASI , "fd_prestat_get" , |_: i32 , _: u32| NO_FILE )?
		.func_wrap( WASI , "clock_time_get" , clock_time_get )?
		.func_wrap( WASI , "clock_res_get" , clock_res_get )?
		.func_wrap( WASI , "random_get" , random_get )?
		.func_wrap( WASI , "poll_oneoff" , poll_oneoff )?
		.func_wrap( WASI , "sched_yield" , || DONE )?
		.func_wrap( WASI , "args_sizes_get" , |caller: Guests , count: u32 , size: u32| {
			sizes( caller , count , size , NAME )
		})?
		.func_wrap( WASI , "args_get" , args_get )?
		.func_wrap( WASI , "environ_sizes_get" , |caller: Guests , count: u32 , size: u32| {
			sizes( caller , count , size , b"" )
		})?
		.func_wrap( WASI , "environ_get" , |_: u32 , _: u32| DONE )?
		.func_wrap( WASI , "proc_exit" , |code: i32| -> wasmtime::Result<()> {
			Err( Ended::Exit( code ).into() )
		})?;
	Ok( () )
}

/// Gives a program everything else that it imports, as a function that answers with an error. One
/// that has no such answer ends the program if it is used.
pub fn link_rest( linker: &mut Linker<Guest> , module: &Module ) -> Result<()> {
	let mut missing = Vec::new();
	for import in module.imports().filter( |import| import.module() == WASI ) {
		if let Some( kind ) = import.ty().func()
			&& kind.results().len() == 1
			&& kind.results().all( |one| matches!( one , ValType::I32 ) )
		{
			missing.push( ( import.name().to_owned() , kind.clone() ) );
		}
	}
	for ( name , kind ) in missing {
		// Those above are there already, and stay.
		let _ = linker.func_new( WASI , &name , kind , |_ , _ , results| {
			results[ 0 ] = Val::I32( NOT_THERE );
			Ok( () )
		});
	}
	linker.define_unknown_imports_as_traps( module )?;
	Ok( () )
}
