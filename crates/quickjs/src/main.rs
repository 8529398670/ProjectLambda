//! Runs the `main.js` of a lambda. This is a program for the WebAssembly runner like any other, and
//! has nothing but the functions that every lambda has there, and the files of its package.
//!
//! What JavaScript sees of them is in `host.js`.

use std::cell::RefCell;
use std::io::{ self , BufRead as _ , Write as _ };
use std::process;
use std::rc::Rc;

use rquickjs::loader::{ ImportAttributes , Loader , Resolver };
use rquickjs::module::Declared;
use rquickjs::prelude::Opt;
use rquickjs::{
	CatchResultExt as _ , Context , Ctx , Error , Exception , Function , Module , Object , Result ,
	Runtime , TypedArray ,
};

/// The name of the script that starts `main.js`.
const OWN: &str = "the host";

/// How deep functions can call one another, as bytes of the stack in the memory of this program.
/// .cargo/config.toml gives it more than that, and the runner many times as much of its own, so this
/// limit is always the first, and the only one that JavaScript can catch.
const STACK: usize = 512 * 1024;

mod host {
	#[ link( wasm_import_module = "lambda_host" ) ]
	unsafe extern "C" {
		pub fn start( ptr: *const u8 , len: usize ) -> u32;
		pub fn wait( id: u32 ) -> i32;
		pub fn which() -> u32;
		pub fn read( ptr: *mut u8 , len: usize ) -> i32;
		pub fn pause( id: u32 , is_paused: i32 );
		pub fn stop( id: u32 );
	}
}

mod files {
	#[ link( wasm_import_module = "lambda_files" ) ]
	unsafe extern "C" {
		pub fn size( ptr: *const u8 , len: usize ) -> i32;
		pub fn load( ptr: *const u8 , len: usize , to: *mut u8 );
	}
}

/// Reads a file of the package.
fn file( name: &str ) -> Option<Vec<u8>> {
	// SAFETY: the pointer and the length are those of a text that lives until after the call.
	let size = usize::try_from( unsafe { files::size( name.as_ptr() , name.len() ) } ).ok()?;
	let mut bytes = vec![ 0; size ];
	// SAFETY: as above, and there is room for as many bytes as the file has.
	unsafe { files::load( name.as_ptr() , name.len() , bytes.as_mut_ptr() ) };
	Some( bytes )
}

/// Waits for the next part of any request. There are no bytes if that request is over.
fn next() -> ( u32 , Option<Vec<u8>> ) {
	// SAFETY: neither takes a pointer.
	let ( size , id ) = unsafe { ( host::wait( 0 ) , host::which() ) };
	if size <= 0 {
		return ( id , None );
	}
	let mut bytes = vec![ 0; size as usize ];
	// SAFETY: there is room for all of it.
	unsafe { host::read( bytes.as_mut_ptr() , bytes.len() ) };
	( id , Some( bytes ) )
}

/// Finds the file that an `import` names.
struct Names;

impl Resolver for Names {
	fn resolve<'js>(
		&mut self ,
		ctx: &Ctx<'js> ,
		base: &str ,
		name: &str ,
		_: Option<ImportAttributes<'js>> ,
	) -> Result<String> {
		if base == OWN {
			return Ok( name.to_owned() );
		}
		let help =
			|why: &str| Exception::throw_type( ctx , &format!( "{base} imports {name:?}, {why}" ) );
		if !name.starts_with( "./" ) && !name.starts_with( "../" ) {
			return Err( help(
				"but only files of the lambda can be imported, such as ./cards.js" ,
			));
		}
		let mut parts: Vec<&str> = base.split( '/' ).collect();
		parts.pop();
		for part in name.split( '/' ) {
			match part {
				"." | "" => {}
				".." if parts.pop().is_none() => {
					return Err( help( "which is outside its folder" ) );
				}
				".." => {}
				part => parts.push( part ) ,
			}
		}
		let path = parts.join( "/" );
		if file( &path ).is_none() {
			return Err( help( "which is not there" ) );
		}
		Ok( path )
	}
}

struct Code;

impl Loader for Code {
	fn load<'js>(
		&mut self ,
		ctx: &Ctx<'js> ,
		name: &str ,
		_: Option<ImportAttributes<'js>> ,
	) -> Result<Module<'js , Declared>> {
		let code = file( name ).ok_or_else( || Error::new_loading( name ) )?;
		if name.ends_with( ".json" ) {
			// JSON is an expression of JavaScript, so nothing has to be changed in it.
			let code = [ &b"export default "[ .. ] , &code ].concat();
			return Module::declare( ctx.clone() , name , code );
		}
		Module::declare( ctx.clone() , name , code )
	}
}

/// How a call ended: with the line of its answer, or with why it broke.
type Ending = Rc<RefCell<Option<std::result::Result<String , String>>>>;

/// What `host.js` is made of.
fn natives<'js>( ctx: &Ctx<'js> , ending: &Ending ) -> Result<Object<'js>> {
	let all = Object::new( ctx.clone() )?;
	let add = |name: &str , function: Function<'js>| all.set( name , function );
	add(
		"start" ,
		Function::new( ctx.clone() , |line: String , beside: Opt<Option<TypedArray<u8>>>| {
			let mut sent = line.into_bytes();
			if let Some( beside ) = beside.0.flatten() {
				sent.push( b'\n' );
				sent.extend( bytes_of( &beside ) );
			}
			// SAFETY: the pointer and the length are those of what lives until after the call.
			unsafe { host::start( sent.as_ptr() , sent.len() ) }
		})? ,
	)?;
	add(
		"pause" ,
		// SAFETY: it takes no pointer.
		Function::new( ctx.clone() , |id: u32 , is: bool| unsafe { host::pause( id , is.into() ) } )? ,
	)?;
	// SAFETY: it takes no pointer.
	add( "stop" , Function::new( ctx.clone() , |id: u32| unsafe { host::stop( id ) } )? )?;
	add(
		"decode" ,
		Function::new( ctx.clone() , |bytes: TypedArray<u8>| {
			String::from_utf8_lossy( &bytes_of( &bytes ) ).into_owned()
		})? ,
	)?;
	add(
		"encode" ,
		Function::new( ctx.clone() , |ctx: Ctx<'js> , text: String| {
			TypedArray::new( ctx , text.into_bytes() )
		})? ,
	)?;
	add(
		"random" ,
		Function::new( ctx.clone() , |ctx: Ctx<'js> , count: usize| {
			let mut bytes = vec![ 0; count ];
			if getrandom::fill( &mut bytes ).is_err() {
				return Err( Exception::throw_message( &ctx , "there is no randomness" ) );
			}
			TypedArray::new( ctx , bytes )
		})? ,
	)?;
	add( "log" , Function::new( ctx.clone() , |text: String| eprintln!( "{text}" ) )? )?;
	let ended = Rc::clone( ending );
	add(
		"finish" ,
		Function::new( ctx.clone() , move |is_answer: bool , text: String| {
			*ended.borrow_mut() = Some( if is_answer { Ok( text ) } else { Err( text ) } );
		})? ,
	)?;
	Ok( all )
}

/// Copies the bytes out of an array.
fn bytes_of( array: &TypedArray<u8> ) -> Vec<u8> {
	// SAFETY: no JavaScript runs while they are copied.
	unsafe { array.as_bytes() }.unwrap_or_default().to_vec()
}

fn give_up( why: &str ) -> ! {
	eprintln!( "{why}" );
	process::exit( 1 )
}

fn run() -> Result<()> {
	let runtime = Runtime::new()?;
	runtime.set_max_stack_size( STACK );
	runtime.set_loader( Names , Code );
	let context = Context::full( &runtime )?;
	let ending = Ending::default();
	context.with( |ctx| {
		let begin = || -> Result<( Function , Function )> {
			let mut options = rquickjs::context::EvalOptions::default();
			options.filename = Some( OWN.to_owned() );
			let make: Function = ctx.eval_with_options( include_str!( "host.js" ) , options )?;
			let host: Object = make.call( ( natives( &ctx , &ending )? , ) )?;
			Ok( ( host.get( "call" )? , host.get( "deliver" )? ) )
		};
		let ( call , deliver ) = match begin().catch( &ctx ) {
			Ok( both ) => both ,
			Err( error ) => give_up( &error.to_string() ) ,
		};
		// A warm one gets a line for each call, and all others only one.
		for line in io::stdin().lock().lines() {
			let line = line.unwrap_or_else( |error| give_up( &error.to_string() ) );
			if let Err( error ) = call.call::<_ , ()>( ( line , ) ).catch( &ctx ) {
				give_up( &error.to_string() );
			}
			let ended = loop {
				if let Err( error ) = ctx.drain_jobs() {
					// A promise keeps its own errors, so this is the end of the memory or the stack.
					give_up( &format!( "{error:?}" ) );
				}
				if let Some( ended ) = ending.borrow_mut().take() {
					break ended;
				}
				let ( id , bytes ) = next();
				if id == 0 {
					break Err( "main.js waits for something that never comes".to_owned() );
				}
				let bytes =
					bytes.map( |bytes| TypedArray::new( ctx.clone() , bytes ) ).transpose()?;
				if let Err( error ) = deliver.call::<_ , ()>( ( id , bytes ) ).catch( &ctx ) {
					give_up( &error.to_string() );
				}
			};
			match ended {
				// One that stays has no answer, and it is never called again.
				Ok( answer ) if answer.is_empty() => process::exit( 0 ) ,
				Ok( answer ) => {
					if writeln!( io::stdout().lock() , "{answer}" ).is_err() {
						give_up( "the answer could not be written" );
					}
				}
				Err( why ) => give_up( &why ) ,
			}
		}
		Ok( () )
	})
}

fn main() {
	if let Err( error ) = run() {
		give_up( &error.to_string() );
	}
	// Nothing has to be tidied up, as all of its memory goes at once.
	process::exit( 0 );
}
