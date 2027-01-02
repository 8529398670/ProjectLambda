//! Runs one lambda once, from a folder, as a command. It is for trying things out
//! on a runner that has no host yet.

use std::collections::BTreeMap;
use std::io::{ self , Read as _ , Write as _ };
use std::path::Path;
use std::process::{ self , ExitCode };
use std::thread;
use std::time::Instant;

use anyhow::{ Context as _ , Result , bail };
use link::client::{ Client , Said };
use link::pack::pack;
use link::{ Pass , Start };

use crate::{ COMMIT , LINK };

/// # Errors
///
/// The runner cannot start it. What the lambda does wrong is in the exit code.
pub fn run( folder: &Path , options: &[ &str ] ) -> Result<ExitCode> {
	let ( mut memory , mut cpu , mut scratch , mut longest ) = ( 256 , 1 , 0 , 60 );
	for pair in options.chunks( 2 ) {
		let [ name , value ] = pair else { bail!( "{} needs a number" , pair[ 0 ] ) };
		let number: u64 = value.parse().with_context( || format!( "{name} {value}" ) )?;
		match *name {
			"--memory" => memory = number ,
			"--cpu" => cpu = u8::try_from( number )? ,
			"--scratch" => scratch = number * 1024 * 1024 ,
			"--time" => longest = number ,
			_ => bail!( "there is no option {name}" ) ,
		}
	}
	let client =
		Client::connect( Path::new( LINK ) , COMMIT , &Pass::random()? ).context( "the runner" )?;
	let tar = pack( folder ).with_context( || folder.display().to_string() )?;
	let id = format!( "try-{}" , process::id() );
	// One is left if this was killed.
	client.delete_disk( &id )?;
	let wasm = [ "main.wasm" , "main.js" ].iter().any( |name| folder.join( name ).exists() );
	let ( files , size ) = ( &mut &tar[ .. ] , tar.len() as u64 );
	if wasm {
		client.make_program( &id , files , size )?;
	} else {
		client.make_disk( &id , files , size )?;
	}
	let start = Start {
		id: id.clone() ,
		root: None ,
		code: Some( id.clone() ) ,
		scratch ,
		memory ,
		cpu ,
		longest ,
		build: None ,
		wasm ,
	};
	let began = Instant::now();
	let ended =
		client.start( &start , &BTreeMap::new() ).map_err( Into::into ).and_then( |mut machine| {
			let mut input = machine.input()?;
			// It is not waited for, because the lambda can end before its input does.
			thread::spawn( move || {
				let mut part = vec![ 0; 64 * 1024 ];
				while let Ok( count @ 1.. ) = io::stdin().read( &mut part ) {
					if input.write( &part[ ..count ] ).is_err() {
						return;
					}
				}
				let _ = input.end();
			});
			loop {
				match machine.hear()? {
					Said::Ready => {}
					Said::Stdout( bytes ) => io::stdout().write_all( bytes )? ,
					Said::Stderr( bytes ) => io::stderr().write_all( bytes )? ,
					Said::Ended( ended ) => return Ok( ended ) ,
					Said::Gone => bail!( "the machine was ended" ) ,
				}
			}
		});
	client.stop( &id )?;
	client.delete_disk( &id )?;
	let ended = ended?;
	io::stdout().flush()?;
	eprintln!( "{ended:?} after {} ms" , began.elapsed().as_millis() );
	Ok( ended
		.code
		.and_then( |code| u8::try_from( code ).ok() )
		.map_or( ExitCode::FAILURE , ExitCode::from ) )
}
