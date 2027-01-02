//! Wasmtime, with the settings that compiled code and every run share.

use std::hash::{ Hash as _ , Hasher };
use std::path::Path;

use anyhow::{ Result , bail };
use wasmparser::{ ExternalKind , Parser , Payload };
use wasmtime::{ Config , Engine , Module };

/// The most of the stack that a lambda can use. A program in JavaScript that calls itself needs a
/// lot of it.
pub const STACK: usize = 8 * 1024 * 1024;

/// # Errors
///
/// This machine cannot run WebAssembly.
pub fn engine() -> Result<Engine> {
	let mut config = Config::new();
	// Without it nothing could stop a program that never ends.
	config.epoch_interruption( true );
	config.max_wasm_stack( STACK );
	// Nothing here uses one, but it cannot be the smaller of the two.
	config.async_stack_size( STACK );
	// One thread and one memory are all that a lambda has.
	config.wasm_multi_memory( false );
	config.wasm_memory64( false );
	Ok( Engine::new( &config )? )
}

/// Compiles a program, and gives what `load` takes.
///
/// # Errors
///
/// With what is wrong with it, as the end of a sentence about the file.
pub fn compile( code: &[ u8 ] ) -> Result<Vec<u8>> {
	check( code )?;
	let compiled = match engine()?.precompile_module( code ) {
		Ok( compiled ) => compiled ,
		Err( error ) => bail!( "is not right: {error:#}" ) ,
	};
	let exports = |kind: ExternalKind , name: &str| {
		let parts = Parser::new( 0 ).parse_all( code );
		let lists = parts.filter_map( |part| match part {
			Ok( Payload::ExportSection( exports ) ) => Some( exports ) ,
			_ => None ,
		});
		lists.flatten().flatten().any( |export| export.kind == kind && export.name == name )
	};
	if !exports( ExternalKind::Func , "_start" ) {
		bail!( "is a library and no program. Build it for wasm32-wasip1, with a main function" );
	}
	if !exports( ExternalKind::Memory , "memory" ) {
		bail!( "does not export its memory" );
	}
	Ok( compiled )
}

/// Looks at the first bytes of a file, which says what the rest is.
fn check( code: &[ u8 ] ) -> Result<()> {
	if !code.starts_with( b"\0asm" ) {
		bail!( "is not WebAssembly" );
	}
	if code.get( 4..8 ) != Some( &[ 1 , 0 , 0 , 0 ] ) {
		bail!( "is a component, and not a plain module. Build it for wasm32-wasip1" );
	}
	Ok( () )
}

/// Loads what [`compile`] made.
///
/// # Errors
///
/// It was made by another version, or for another machine.
#[ allow( unsafe_code ) ]
pub fn load( engine: &Engine , file: &Path ) -> Result<Module> {
	// SAFETY: the file has to be what `Module::serialize` gave, because its machine code is run as
	// it is. Only the process that compiles writes such files, into a folder that no lambda can
	// reach, and the runner compares each with the hash that it had then.
	Ok( unsafe { Module::deserialize_file( engine , file )? } )
}

/// Stands for the version of Wasmtime, its settings and this kind of processor. What was compiled
/// with another one cannot be loaded.
///
/// # Errors
///
/// As [`engine`].
pub fn stamp() -> Result<String> {
	/// The usual one is not the same in every version of Rust.
	struct Fnv( u64 );
	impl Hasher for Fnv {
		fn write( &mut self , bytes: &[ u8 ] ) {
			for byte in bytes {
				self.0 = ( self.0 ^ u64::from( *byte ) ).wrapping_mul( 0x0100_0000_01b3 );
			}
		}
		fn finish( &self ) -> u64 {
			self.0
		}
	}
	let mut hasher = Fnv( 0xcbf2_9ce4_8422_2325 );
	engine()?.precompile_compatibility_hash().hash( &mut hasher );
	Ok( format!( "{:016x}" , hasher.finish() ) )
}
