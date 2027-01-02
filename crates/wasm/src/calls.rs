//! The functions of `lambda_host`, with which a lambda reaches the host, and those with which
//! JavaScript gets its files.
//!
//! Every pointer and every length is checked against the memory of the lambda. One that is wrong
//! ends it, with a sentence that says so.

use anyhow::Result;
use bytes::Bytes;
use wasmtime::{ Caller , Linker , Memory };

use crate::answers::{ Ended , Held , Next };
use crate::program::Guest;
use crate::requests::Started;

/// The module that a lambda imports them from.
const HOST: &str = "lambda_host";
/// The one for the engine of JavaScript.
const FILES: &str = "lambda_files";

fn memory( caller: &mut Caller<'_ , Guest> ) -> Result<Memory , Ended> {
	let memory = caller.get_export( "memory" ).and_then( wasmtime::Extern::into_memory );
	memory.ok_or_else( || Ended::Wrong( "it does not export its memory".to_owned() ) )
}

/// Where something is in the memory of the lambda.
fn range( size: usize , ptr: u32 , len: u32 ) -> Result<std::ops::Range<usize> , Ended> {
	let start = ptr as usize;
	let end = start.checked_add( len as usize ).filter( |end| *end <= size );
	let end = end.ok_or_else( || {
		Ended::Wrong( format!(
			"it gave the host {len} bytes at {ptr}, which is outside its memory"
		))
	})?;
	Ok( start..end )
}

/// Reads bytes of the lambda's memory.
pub fn bytes_at<'a>(
	caller: &'a mut Caller<'_ , Guest> ,
	ptr: u32 ,
	len: u32 ,
) -> Result<&'a [ u8 ] , Ended> {
	let all = memory( caller )?.data( &*caller );
	Ok( &all[ range( all.len() , ptr , len )? ] )
}

/// Writes into the lambda's memory.
pub fn put( caller: &mut Caller<'_ , Guest> , ptr: u32 , bytes: &[ u8 ] ) -> Result<() , Ended> {
	let all = memory( caller )?.data_mut( caller );
	let len = u32::try_from( bytes.len() ).map_err( |_| Ended::Wrong( "it is too long".to_owned() ) )?;
	let place = range( all.len() , ptr , len )?;
	all[ place ].copy_from_slice( bytes );
	Ok( () )
}

/// A length as the lambda gets it. Nothing that is held for it can be longer.
fn length( bytes: usize ) -> i32 {
	i32::try_from( bytes ).unwrap_or( i32::MAX )
}

/// Sends one request. Gives its number, which is above 0.
fn start( mut caller: Caller<'_ , Guest> , ptr: u32 , len: u32 ) -> wasmtime::Result<u32> {
	let memory = std::sync::Arc::clone( &caller.data().answers.memory );
	let bytes = bytes_at( &mut caller , ptr , len )?;
	if bytes.len() > memory.room() {
		return Err( Ended::OutOfMemory.into() );
	}
	let sent = Held::new( Bytes::copy_from_slice( bytes ) , &memory )?;
	let guest = caller.data();
	let started = Started::new( &guest.answers , guest.input.call() , sent )?;
	let id = started.id();
	// The other side is there for as long as this process.
	guest.starts.send( started ).map_err( |_| Ended::Stopped )?;
	Ok( id )
}

/// Waits for the next part and gives its length, or 0 if there is no more.
fn wait( mut caller: Caller<'_ , Guest> , id: u32 ) -> wasmtime::Result<i32> {
	let guest = caller.data_mut();
	// What was not read of the last part is not wanted.
	guest.part = None;
	let next = guest.answers.wait( id )?;
	Ok( match next {
		Next::Part( id , held ) => {
			guest.which = id;
			let size = length( held.bytes.len() );
			guest.part = Some( held );
			size
		}
		Next::Over( id ) => {
			guest.which = id;
			0
		}
		Next::Nothing => {
			guest.which = 0;
			0
		}
	})
}

/// Copies the next bytes of the last part, and says how many.
fn read( mut caller: Caller<'_ , Guest> , ptr: u32 , len: u32 ) -> wasmtime::Result<i32> {
	// Also if there is nothing to read.
	bytes_at( &mut caller , ptr , len )?;
	let Some( part ) = &mut caller.data_mut().part else { return Ok( 0 ) };
	let count = part.bytes.len().min( len as usize );
	let bytes = part.bytes.split_to( count );
	put( &mut caller , ptr , &bytes )?;
	Ok( length( count ) )
}

pub fn link( linker: &mut Linker<Guest> ) -> Result<()> {
	linker.func_wrap( HOST , "start" , start )?;
	linker.func_wrap( HOST , "wait" , wait )?;
	linker.func_wrap( HOST , "which" , |caller: Caller<'_ , Guest>| caller.data().which )?;
	linker.func_wrap( HOST , "read" , read )?;
	linker.func_wrap( HOST , "pause" , |caller: Caller<'_ , Guest> , id: u32 , is_paused: i32| {
		caller.data().answers.pause( id , is_paused != 0 );
	})?;
	linker.func_wrap( HOST , "stop" , |caller: Caller<'_ , Guest> , id: u32| {
		caller.data().answers.stop( id )
	})?;
	Ok( () )
}

/// How long a file of the package is, or -1 if it is not there.
fn size( mut caller: Caller<'_ , Guest> , ptr: u32 , len: u32 ) -> wasmtime::Result<i32> {
	let name = String::from_utf8_lossy( bytes_at( &mut caller , ptr , len )? ).into_owned();
	Ok( caller.data().files.get( &name ).map_or( -1 , |file| length( file.len() ) ) )
}

/// Copies a whole file, for which there has to be room.
fn load( mut caller: Caller<'_ , Guest> , ptr: u32 , len: u32 , to: u32 ) -> wasmtime::Result<()> {
	let name = String::from_utf8_lossy( bytes_at( &mut caller , ptr , len )? ).into_owned();
	let files = std::sync::Arc::clone( &caller.data().files );
	put( &mut caller , to , files.get( &name ).unwrap_or_default() )?;
	Ok( () )
}

pub fn link_files( linker: &mut Linker<Guest> ) -> Result<()> {
	linker.func_wrap( FILES , "size" , size )?;
	linker.func_wrap( FILES , "load" , load )?;
	Ok( () )
}
