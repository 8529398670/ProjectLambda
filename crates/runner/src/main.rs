use std::env;
use std::path::Path;
use std::process::ExitCode;

use runner::processes::guard;
use runner::{ COMMIT , LINK , packed , serve , try_one };

const USAGE: &str = "\
runner serve                     start virtual machines for the host
runner health                    whether the running one works
runner version                   the commit it was built from
runner try FOLDER [--memory MB] [--cpu N] [--scratch MB] [--time SECONDS]
                                 run the lambda in FOLDER once, with this command's
                                 stdin and stdout, in the runner that has no host yet
runner packed COMMAND            in the image of a packed app: serve runs it, and all
                                 else is a command of the host";

fn main() -> ExitCode {
	let words: Vec<String> = env::args().skip( 1 ).collect();
	let words: Vec<&str> = words.iter().map( String::as_str ).collect();
	let result = match words[ .. ] {
		[ "serve" ] => serve::serve( &serve::Places::default() , serve::Kind::Machines )
			.map( |()| ExitCode::SUCCESS ) ,
		[ "health" ] => serve::health( Path::new( LINK ) ).map( |()| ExitCode::SUCCESS ) ,
		[ "version" ] => {
			println!( "{COMMIT}" );
			Ok( ExitCode::SUCCESS )
		}
		[ "packed" , ref words @ .. ] => packed::run( words ) ,
		// These are for this program itself.
		[ "beside" , kind ] => packed::serve( kind ).map( |()| ExitCode::SUCCESS ) ,
		[ "end" , process ] => packed::end( process , false ).map( |()| ExitCode::SUCCESS ) ,
		[ "end" , process , "now" ] => packed::end( process , true ).map( |()| ExitCode::SUCCESS ) ,
		[ wasm::WORD , ref words @ .. ] => wasm::main( words ).map( |()| ExitCode::SUCCESS ) ,
		[ "guard" , ref words @ .. ] => guard::guard( words ).map( |()| ExitCode::SUCCESS ) ,
		[ "sweep" , ref words @ .. ] => guard::sweep( words ).map( |()| ExitCode::SUCCESS ) ,
		[ "try" , folder , ref options @ .. ] => try_one::run( Path::new( folder ) , options ) ,
		_ => {
			eprintln!( "{USAGE}" );
			return ExitCode::from( 2 );
		}
	};
	result.unwrap_or_else( |error| {
		eprintln!( "error: {error:#}" );
		ExitCode::FAILURE
	})
}
