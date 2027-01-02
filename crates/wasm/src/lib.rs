//! Runs lambdas that are WebAssembly, and those in JavaScript, whose engine is WebAssembly too.
//!
//! Each run is a process of its own, which this crate is the whole of: the program with the host
//! in it starts itself once more with the words below. It talks with the host in the same frames as
//! the first program of a virtual machine, so the host treats both alike. In the runner's container
//! it gets a wall and a filter on system calls. On a Mac it has neither, and only WebAssembly keeps
//! the lambda in.

mod answers;
mod calls;
mod engine;
mod files;
mod filter;
mod input;
mod net;
mod program;
mod requests;
#[ cfg( test ) ]
mod tests;
mod wasi;

use std::io::{ self , Read as _ , Write as _ };
use std::process;

use anyhow::{ Result , bail };

pub use self::engine::{ compile , stamp };
pub use self::program::{ Kind , Run };

/// The word with which a program starts itself as this.
pub const WORD: &str = "wasm";

/// What `compile` ends with if something is wrong with the lambda. Then that is on stdout.
pub const WRONG: i32 = 9;

/// The engine for JavaScript, which crates/quickjs/build.sh made.
#[ must_use ]
pub fn javascript() -> &'static [ u8 ] {
	include_bytes!( "../../quickjs/quickjs.wasm" )
}

/// Does what the words after [`WORD`] say: `compile`, or what [`Run::words`] gave.
///
/// # Errors
///
/// It could not begin. What is wrong with the lambda goes to the host.
pub fn main( words: &[ &str ] ) -> Result<()> {
	match words {
		[ "compile" ] => compile_here() ,
		[ "run" , words @ .. ] => program::run( &Run::read( words )? ) ,
		_ => bail!( "these words are only for this program itself" ) ,
	}
}

/// Compiles what is on stdin, and writes what comes out on stdout. The code can be from anybody, so
/// nothing of it is looked at before the filter is closed.
fn compile_here() -> Result<()> {
	let mut code = Vec::new();
	io::stdin().read_to_end( &mut code )?;
	filter::close()?;
	let ( code , said ) = match compile( &code ) {
		Ok( compiled ) => ( 0 , compiled ) ,
		Err( error ) => ( WRONG , format!( "{error:#}" ).into_bytes() ) ,
	};
	let mut stdout = io::stdout();
	stdout.write_all( &said )?;
	stdout.flush()?;
	process::exit( code );
}
