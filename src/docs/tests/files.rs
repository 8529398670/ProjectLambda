//! Files that are attached to docs. The tests seal them as the shell does.

use std::slice;

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;

use super::keyed::Docs3;
use super::sealed::{ A , B };
use super::*;
use crate::encryption::{
	BODY_GROWS , DocKey , FileKey , FilesKey , hash_piece , open_file_info , open_piece , seal_body ,
	seal_file_info , seal_piece , unwrap_file_key , unwrap_files_keys , wrap_file_key ,
	wrap_files_keys ,
};
use crate::store::{ FILES , FILES_OF_DOC };
use crate::wire::Beside;

const PIECE: usize = 1000;

fn text( raw: &[ u8 ] ) -> String {
	URL_SAFE_NO_PAD.encode( raw )
}

fn raw( value: &Value ) -> Vec<u8> {
	URL_SAFE_NO_PAD.decode( value.as_str().unwrap() ).unwrap()
}

/// Something to put in a file, which is different everywhere.
fn contents( size: usize ) -> Vec<u8> {
	( 0..size ).map( |at| ( at * 7 + at / 251 ) as u8 ).collect()
}

/// A file as the shell has it.
pub struct Own {
	key: FileKey ,
	pub id: Uuid ,
	bytes: Vec<u8> ,
}

impl Own {
	pub fn new( size: usize ) -> Self {
		let key = FileKey::random();
		Self { id: key.id() , key , bytes: contents( size ) }
	}

	pub fn info( &self , name: &str ) -> String {
		let info = json!( { "name": name , "type": "text/plain" , "size": self.bytes.len() } );
		text( &seal_file_info( &self.key , self.id , info.to_string().as_bytes() ) )
	}

	pub fn pieces( &self ) -> Vec<Vec<u8>> {
		let pieces = self.bytes.chunks( PIECE ).enumerate();
		pieces.map( |( at , piece )| seal_piece( &self.key , self.id , at as u64 , piece ) ).collect()
	}

	/// What begins it in a doc that the host can open.
	pub fn start( &self , doc: &str ) -> Value {
		json!( {
			"collection": "cards" , "doc": doc , "id": self.id.to_string() , "size": self.bytes.len() ,
			"info": self.info( "a.txt" ) , "file_key": self.key.reveal() ,
		})
	}
}

fn named( file: Uuid ) -> Value {
	json!( { "file": file.to_string() } )
}

impl Host {
	/// Sends a request with bytes, and gives what comes back with the answer.
	fn with_bytes(
		&self ,
		key: &str ,
		verb: &str ,
		input: &Value ,
		bytes: &[ u8 ] ,
	) -> ( Result<Value , Failure> , Option<Beside> ) {
		let sent = Sent {
			body: json!( { "verb": verb , "input": input } ).to_string().into_bytes() ,
			beside: Some( bytes.to_vec() ) ,
			bearer: Some( key.to_owned() ) ,
			..Sent::default()
		};
		let envelope = self.dispatcher.answer( sent );
		let outcome =
			envelope.outcome.map( |json| serde_json::from_str( &json.to_string() ).unwrap() );
		( outcome , envelope.beside )
	}

	pub fn piece( &self , file: Uuid , number: usize , bytes: &[ u8 ] ) -> Result<Value , Failure> {
		let input = json!( { "file": file.to_string() , "piece": number , "hash": hash_piece( bytes ) } );
		self.with_bytes( "page one" , "files.send" , &input , bytes ).0
	}

	/// Sends a whole file as a page.
	pub fn upload( &self , own: &Own , start: &Value ) {
		self.send( "files.start" , start ).unwrap();
		for ( at , piece ) in own.pieces().iter().enumerate() {
			self.piece( own.id , at , piece ).unwrap();
		}
		self.send( "files.finish" , &named( own.id ) ).unwrap();
	}

	/// Reads a file as a page, and opens it.
	fn download( &self , own: &Own ) -> Vec<u8> {
		let mut all = Vec::new();
		for number in 0..own.bytes.len().div_ceil( PIECE ) as u64 {
			let input = json!( { "file": own.id.to_string() , "piece": number } );
			let ( outcome , beside ) = self.with_bytes( "page one" , "files.read" , &input , b"" );
			outcome.unwrap();
			let Some( Beside::Piece( piece ) ) = beside else { panic!( "no piece came" ) };
			all.extend( open_piece( &own.key , own.id , number , &piece.bytes ).unwrap() );
		}
		all
	}

	/// Writes a file as a lambda.
	pub fn write( &self , key: &str , input: &Value , bytes: &[ u8 ] ) -> Result<Value , String> {
		let ( outcome , beside ) = self.with_bytes( key , "files.start" , input , b"" );
		outcome.map_err( |failure| failure.code.into_owned() )?;
		let Some( Beside::Writer( mut writer ) ) = beside else { panic!( "nothing takes the file" ) };
		let done = bytes.chunks( 333 ).try_for_each( |some| writer.push( some ) );
		let done = done.and_then( |()| writer.finish() );
		let done = done.map_err( |error| code_of( &error ) )?;
		Ok( serde_json::from_str( &done.to_string() ).unwrap() )
	}

	/// Reads a file as a lambda.
	pub fn read_as( &self , key: &str , input: &Value ) -> Result<( Value , Vec<u8> ) , String> {
		let ( outcome , beside ) = self.with_bytes( key , "files.read" , input , b"" );
		let about = outcome.map_err( |failure| failure.code.into_owned() )?;
		let Some( Beside::Reader( reader ) ) = beside else { panic!( "nothing reads the file" ) };
		let pieces = reader.size().div_ceil( reader.piece() );
		let read = ( 0..pieces ).map( |number| reader.read( number ) ).collect::<Result<Vec<_>>>();
		Ok( ( about , read.map_err( |error| code_of( &error ) )?.concat() ) )
	}

	fn on_disk( &self ) -> usize {
		let folder = instance_dir( self.folder.path() , self.instance.id ).join( "files" );
		fs::read_dir( folder ).map_or( 0 , Iterator::count )
	}

	/// How many records there are of files.
	fn records( &self ) -> usize {
		let count = |tx: &Tx| {
			let ( files , places ) = ( tx.all::<Value>( FILES )? , tx.all::<()>( FILES_OF_DOC )? );
			assert_eq!( files.len() , places.len() );
			Ok( files.len() )
		};
		self.instance.database.view( count ).unwrap()
	}
}

fn code_of( error: &anyhow::Error ) -> String {
	error.downcast_ref::<Failure>()
		.map_or_else( || format!( "{error:#}" ) , |one| one.code.to_string() )
}

#[ test ]
fn every_size() {
	let host = Host::new();
	host.card( "a" , &json!( {} ) );
	for size in [ 0 , 1 , PIECE , PIECE + 1 , 5 * PIECE - 1 ] {
		let own = Own::new( size );
		host.upload( &own , &own.start( "a" ) );
		assert!( host.download( &own ) == own.bytes , "{size}" );
		let shown = host.send( "files.details" , &named( own.id ) ).unwrap();
		assert_eq!( ( &shown[ "size" ] , &shown[ "doc" ] ) , ( &json!( size ) , &json!( "a" ) ) );
		assert_eq!( raw( &shown[ "file_key" ] ) , raw( &own.key.reveal().into() ) );
		let ( about , bytes ) = host.read_as( "lambda one" , &named( own.id ) ).unwrap();
		assert!( bytes == own.bytes , "{size}" );
		assert_eq!( ( &about[ "name" ] , &about[ "type" ] ) , ( &json!( "a.txt" ) , &json!( "text/plain" ) ) );
		assert_eq!( ( about.get( "file_key" ) , about.get( "info" ) ) , ( None , None ) );

		let input = json!( { "collection": "cards" , "doc": "a" , "name": "b" , "type": "a/b" } );
		let made = host.write( "lambda one" , &input , &own.bytes ).unwrap();
		assert_eq!( made[ "size" ] , size );
		let id = made[ "id" ].as_str().unwrap().parse().unwrap();
		assert!( host.read_as( "lambda one" , &named( id ) ).unwrap().1 == own.bytes , "{size}" );
		// A page can open what a lambda made.
		let shown = host.send( "files.details" , &named( id ) ).unwrap();
		let key = FileKey::read( raw( &shown[ "file_key" ] ) ).unwrap();
		let info = open_file_info( &key , id , &raw( &shown[ "info" ] ) ).unwrap();
		let info: Value = serde_json::from_slice( &info ).unwrap();
		assert_eq!( info , json!( { "name": "b" , "type": "a/b" , "size": size } ) );
		assert!( host.download( &Own { key , id , bytes: own.bytes } ) == contents( size ) );
	}
	assert_eq!( ( host.records() , host.on_disk() ) , ( 10 , 10 ) );
}

#[ test ]
fn an_upload_goes_on() {
	let host = Host::new();
	host.card( "a" , &json!( {} ) );
	let ( own , start ) = ( Own::new( 2500 ) , |own: &Own| own.start( "a" ) );
	let pieces = own.pieces();
	let progress = |arrived: &Value| json!( { "id": own.id.to_string() , "piece": PIECE , "pieces": 3 , "arrived": arrived } );
	assert_eq!( host.send( "files.start" , &start( &own ) ).unwrap() , progress( &json!( [] ) ) );
	host.piece( own.id , 2 , &pieces[ 2 ] ).unwrap();
	// The answer did not get there, so it comes again and is sealed anew.
	host.piece( own.id , 2 , &own.pieces()[ 2 ] ).unwrap();
	assert_eq!( host.send( "files.start" , &start( &own ) ).unwrap() , progress( &json!( [ 2 ] ) ) );

	let host = host.reopen();
	let arrived = host.send( "files.arrived" , &named( own.id ) ).unwrap();
	assert_eq!( arrived , progress( &json!( [ 2 ] ) ) );
	let list = |unfinished: bool| {
		let input = json!( { "collection": "cards" , "doc": "a" , "unfinished": unfinished } );
		host.send( "files.list" , &input ).unwrap()[ "items" ].as_array().unwrap().len()
	};
	assert_eq!( ( list( true ) , list( false ) ) , ( 1 , 0 ) );
	// Nobody can read what is not finished.
	assert_eq!( code( host.send( "files.details" , &named( own.id ) ) ) , "no_file" );
	assert_eq!( host.read_as( "lambda one" , &named( own.id ) ).unwrap_err() , "no_file" );
	let failure = host.send( "files.finish" , &named( own.id ) ).unwrap_err();
	assert_eq!( ( &*failure.code , &failure.details[ "missing" ] ) , ( "bad_file" , &2.into() ) );
	host.piece( own.id , 0 , &pieces[ 0 ] ).unwrap();
	host.piece( own.id , 1 , &pieces[ 1 ] ).unwrap();
	for _ in 0..2 {
		host.send( "files.finish" , &named( own.id ) ).unwrap();
	}
	assert_eq!( ( list( true ) , list( false ) ) , ( 0 , 1 ) );
	assert!( host.download( &own ) == own.bytes );
	// It never changes after that.
	assert_eq!( code( host.piece( own.id , 0 , &pieces[ 0 ] ) ) , "no_file" );
	assert_eq!( code( host.send( "files.start" , &start( &own ) ) ) , "id_taken" );

	let other = Own::new( 10 );
	host.send( "files.start" , &start( &other ) ).unwrap();
	assert_eq!( code( host.send( "files.delete" , &named( other.id ) ) ) , "no_file" );
	host.send( "files.cancel" , &named( other.id ) ).unwrap();
	assert_eq!( ( host.records() , host.on_disk() ) , ( 1 , 1 ) );
}

#[ test ]
fn a_file_whose_size_comes_last() {
	let host = Host::new();
	host.card( "a" , &json!( {} ) );
	let own = Own::new( 2500 );
	let pieces = own.pieces();
	let mut start = own.start( "a" );
	start[ "size" ] = 900_000.into();
	let info = json!( { "name": "a.txt" , "type": "text/plain" , "size": 900_000 } );
	start[ "info" ] = text( &seal_file_info( &own.key , own.id , info.to_string().as_bytes() ) ).into();
	host.send( "files.start" , &start ).unwrap();
	for ( at , piece ) in pieces.iter().enumerate().take( 2 ) {
		host.piece( own.id , at , piece ).unwrap();
	}
	let trim = |size: u64| {
		let info = json!( { "name": "a.txt" , "type": "text/plain" , "size": size } );
		let info = text( &seal_file_info( &own.key , own.id , info.to_string().as_bytes() ) );
		host.send(
			"files.trim" ,
			&json!( { "file": own.id.to_string() , "size": size , "info": info } ) ,
		)
	};
	// It never grows, and no piece that is there is cut or left out.
	for size in [ 900_001 , 1999 , 1000 , 0 ] {
		assert_eq!( code( trim( size ) ) , "bad_input" , "{size}" );
	}
	// The answer can get lost, so it comes twice.
	for _ in 0..2 {
		assert_eq!( trim( 2500 ).unwrap()[ "pieces" ] , 3 );
	}
	assert_eq!( code( host.send( "files.finish" , &named( own.id ) ) ) , "bad_file" );
	host.piece( own.id , 2 , &pieces[ 2 ] ).unwrap();
	host.send( "files.finish" , &named( own.id ) ).unwrap();
	assert!( host.download( &own ) == own.bytes );
	assert_eq!( code( trim( 2500 ) ) , "no_file" );
}

#[ test ]
fn pieces_that_are_wrong() {
	let host = Host::new();
	host.card( "a" , &json!( {} ) );
	let ( own , other ) = ( Own::new( 2500 ) , Own::new( 2500 ) );
	host.upload( &own , &own.start( "a" ) );
	let start = Own::new( 2500 );
	host.send( "files.start" , &start.start( "a" ) ).unwrap();
	let pieces = start.pieces();
	assert_eq!( code( host.piece( start.id , 3 , &pieces[ 0 ] ) ) , "bad_file" );
	assert_eq!( code( host.piece( start.id , 2 , &pieces[ 0 ] ) ) , "bad_file" );
	assert_eq!( code( host.piece( start.id , 0 , &pieces[ 0 ][ 1.. ] ) ) , "bad_file" );
	let input = json!( { "file": start.id.to_string() , "piece": 0 , "hash": hash_piece( b"" ) } );
	assert_eq!( code( host.with_bytes( "page one" , "files.send" , &input , &pieces[ 0 ] ).0 ) , "bad_file" );
	assert_eq!( code( host.send( "files.send" , &input ) ) , "bad_request" );
	let input = json!( { "file": own.id.to_string() , "piece": 3 } );
	assert_eq!( code( host.with_bytes( "page one" , "files.read" , &input , b"" ).0 ) , "bad_file" );

	// Whatever happens to them on the disk, whoever reads them notices.
	let path = instance_dir( host.folder.path() , host.instance.id ).join( "files" );
	let path = path.join( own.id.to_string() );
	let good = fs::read( &path ).unwrap();
	let sealed = PIECE + BODY_GROWS;
	let changed = [ &good[ ..50 ] , &[ good[ 50 ] ^ 1 ] , &good[ 51.. ] ].concat();
	let swapped = [ &good[ sealed..2 * sealed ] , &good[ ..sealed ] , &good[ 2 * sealed.. ] ].concat();
	let repeated = [ &good[ ..sealed ] , &good[ ..sealed ] , &good[ 2 * sealed.. ] ].concat();
	let missing = good[ ..2 * sealed ].to_vec();
	let foreign = other.pieces().concat();
	for ( what , bytes ) in [ changed , swapped , repeated , missing , foreign ].iter().enumerate() {
		fs::write( &path , bytes ).unwrap();
		assert!( host.read_as( "lambda one" , &named( own.id ) ).is_err() , "{what}" );
	}
	fs::write( &path , good ).unwrap();
	assert!( host.read_as( "lambda one" , &named( own.id ) ).unwrap().1 == own.bytes );
}

#[ test ]
fn who_reaches_a_file() {
	let host = Host::new();
	host.card( "a" , &json!( {} ) );
	let own = Own::new( 10 );
	host.upload( &own , &own.start( "a" ) );
	let begun = Own::new( 10 );
	host.send( "files.start" , &begun.start( "a" ) ).unwrap();
	for ( verb , file ) in [
		( "files.details" , own.id ) ,
		( "files.rename" , own.id ) ,
		( "files.delete" , own.id ) ,
		( "files.arrived" , begun.id ) ,
		( "files.finish" , begun.id ) ,
		( "files.cancel" , begun.id ) ,
	] {
		assert_eq!( code( host.send_as( "page other" , verb , &named( file ) ) ) , "no_file" , "{verb}" );
	}
	let read = json!( { "file": own.id.to_string() , "piece": 0 } );
	assert_eq!( code( host.with_bytes( "page other" , "files.read" , &read , b"" ).0 ) , "no_file" );
	assert_eq!( host.read_as( "lambda other" , &named( own.id ) ).unwrap_err() , "no_file" );
	let start = Own::new( 1 ).start( "a" );
	assert_eq!( code( host.send_as( "page other" , "files.start" , &start ) ) , "not_found" );
	let list = json!( { "collection": "cards" , "doc": "a" } );
	assert_eq!( code( host.send_as( "page other" , "files.list" , &list ) ) , "not_found" );
	assert_eq!( code( host.send_as( "lambda one" , "files.cancel" , &named( begun.id ) ) ) , "not_allowed" );
	// This one can only be read.
	let mut start = Own::new( 1 ).start( "a" );
	start[ "collection" ] = "reports".into();
	assert_eq!( code( host.send( "files.start" , &start ) ) , "not_allowed" );
	assert_eq!( code( host.send( "files.details" , &named( Uuid::random() ) ) ) , "no_file" );
	// An ID that does not follow from the key is one of someone who wants to mislead.
	let mut start = Own::new( 1 ).start( "a" );
	start[ "id" ] = Uuid::random().to_string().into();
	assert_eq!( code( host.send( "files.start" , &start ) ) , "bad_input" );
	let mut start = Own::new( 1 ).start( "a" );
	start[ "size" ] = 2.into();
	assert_eq!( code( host.send( "files.start" , &start ) ) , "bad_input" );
}

#[ test ]
fn names_and_small_copies() {
	let host = Host::new();
	host.card( "a" , &json!( {} ) );
	host.card( "b" , &json!( {} ) );
	let own = Own::new( 10 );
	host.upload( &own , &own.start( "a" ) );
	let rename = json!( { "file": own.id.to_string() , "info": own.info( "c.txt" ) } );
	host.send( "files.rename" , &rename ).unwrap();
	assert_eq!( host.read_as( "lambda one" , &named( own.id ) ).unwrap().0[ "name" ] , "c.txt" );
	let wrong = json!( { "file": own.id.to_string() , "info": own.info( "c/d" ) } );
	assert_eq!( code( host.send( "files.rename" , &wrong ) ) , "bad_input" );
	let rename = json!( { "file": own.id.to_string() , "name": "Ünlocked 🔑" } );
	host.send_as( "lambda one" , "files.rename" , &rename ).unwrap();
	let details = host.send_as( "lambda one" , "files.details" , &named( own.id ) ).unwrap();
	assert_eq!( details[ "name" ] , "Ünlocked 🔑" );

	let small = json!( {
		"collection": "cards" , "doc": "a" , "name": "s" , "copy_of": own.id.to_string() , "copy": "small" ,
	});
	for size in [ 5 , 6 ] {
		// The second one takes the place of the first.
		host.write( "lambda one" , &small , &contents( size ) ).unwrap();
		assert_eq!( ( host.records() , host.on_disk() ) , ( 2 , 2 ) );
		let mut read = named( own.id );
		read[ "copy" ] = "small".into();
		assert_eq!( host.read_as( "lambda one" , &read ).unwrap().1.len() , size );
		read[ "copy" ] = "medium".into();
		assert_eq!( host.read_as( "lambda one" , &read ).unwrap().1.len() , 10 );
	}
	let mut elsewhere = small.clone();
	elsewhere[ "doc" ] = "b".into();
	assert_eq!( host.write( "lambda one" , &elsewhere , b"" ).unwrap_err() , "no_file" );
	let mut other = small;
	other[ "copy" ] = "huge".into();
	assert_eq!( host.write( "lambda one" , &other , b"" ).unwrap_err() , "bad_input" );
	let listed =
		host.send( "files.list" , &json!( { "collection": "cards" , "doc": "a" } ) ).unwrap();
	assert_eq!( listed[ "items" ].as_array().unwrap().len() , 1 );
	assert_eq!( listed[ "items" ][ 0 ][ "copies" ][ "small" ][ "size" ] , 6 );
	host.send( "files.delete" , &named( own.id ) ).unwrap();
	assert_eq!( code( host.send( "files.details" , &named( own.id ) ) ) , "no_file" );
	assert_eq!( ( host.records() , host.on_disk() ) , ( 2 , 2 ) );
	host.send( "files.restore" , &named( own.id ) ).unwrap();
	assert!( host.download( &own ) == own.bytes );
	let mut read = named( own.id );
	read[ "copy" ] = "small".into();
	assert_eq!( host.read_as( "lambda one" , &read ).unwrap().1.len() , 6 );
	let mut for_good = named( own.id );
	for_good[ "for_good" ] = true.into();
	host.send( "files.delete" , &for_good ).unwrap();
	assert_eq!( ( host.records() , host.on_disk() ) , ( 0 , 0 ) );
	assert_eq!( code( host.send( "files.restore" , &named( own.id ) ) ) , "no_file" );
}

#[ test ]
fn the_trash_of_files() {
	let host = Host::new();
	host.card( "a" , &json!( {} ) );
	let all = [ Own::new( 10 ) , Own::new( 20 ) , Own::new( 30 ) ];
	for own in &all {
		host.upload( own , &own.start( "a" ) );
		host.send( "files.delete" , &named( own.id ) ).unwrap();
	}
	let cards = json!( { "collection": "cards" } );
	let trash = |caller: &str| {
		let found = host.send_as( caller , "files.trash" , &cards ).unwrap();
		found[ "items" ].as_array().unwrap().len()
	};
	assert_eq!( ( trash( "page one" ) , trash( "page other" ) ) , ( 3 , 0 ) );
	for verb in [ "files.restore" , "files.purge" ] {
		assert_eq!( code( host.send_as( "page other" , verb , &named( all[ 0 ].id ) ) ) , "no_file" );
	}
	host.send( "files.purge" , &named( all[ 0 ].id ) ).unwrap();
	assert_eq!( ( trash( "page one" ) , host.on_disk() ) , ( 2 , 2 ) );
	host.send( "files.restore" , &named( all[ 1 ].id ) ).unwrap();
	assert!( host.download( &all[ 1 ] ) == all[ 1 ].bytes );
	let mut every = cards.clone();
	every[ "all" ] = true.into();
	host.send( "files.purge" , &every ).unwrap();
	assert_eq!( ( trash( "page one" ) , host.on_disk() , host.records() ) , ( 0 , 1 , 1 ) );
}

#[ test ]
fn files_go_with_their_doc() {
	let host = Host::new();
	for id in [ "a" , "b" ] {
		host.card( id , &json!( {} ) );
		for _ in 0..3 {
			let own = Own::new( 10 );
			host.upload( &own , &own.start( id ) );
		}
	}
	let change = |id: &str| json!( { "collection": "cards" , "id": id , "fields": { "n": 1 } } );
	for _ in 0..3 {
		host.send( "docs.set" , &change( "b" ) ).unwrap();
	}
	host.send( "docs.delete" , &json!( { "collection": "cards" , "id": "a" } ) ).unwrap();
	// They are out of reach, and come back with it.
	let of_a = json!( { "collection": "cards" , "doc": "a" } );
	assert_eq!( code( host.send( "files.list" , &of_a ) ) , "not_found" );
	assert_eq!( ( host.records() , host.on_disk() ) , ( 6 , 6 ) );
	let a = json!( { "collection": "cards" , "id": "a" } );
	host.send( "docs.restore" , &a ).unwrap();
	let listed = host.send( "files.list" , &of_a ).unwrap();
	assert_eq!( listed[ "items" ].as_array().unwrap().len() , 3 );
	host.send( "docs.delete" , &a ).unwrap();
	host.send( "docs.purge" , &a ).unwrap();
	assert_eq!( ( host.records() , host.on_disk() ) , ( 3 , 3 ) );
	let input = json!( { "collection": "cards" , "doc": "b" , "name": "one more" } );
	host.write( "lambda one" , &input , b"abc" ).unwrap();
}

#[ test ]
fn what_does_not_come_whole_goes() {
	let host = Host::new();
	host.card( "a" , &json!( {} ) );
	let input = json!( { "collection": "cards" , "doc": "a" , "name": "b" } );
	let begin = || {
		let ( outcome , beside ) = host.with_bytes( "lambda one" , "files.start" , &input , b"" );
		outcome.unwrap();
		let Some( Beside::Writer( writer ) ) = beside else { panic!( "nothing takes the file" ) };
		writer
	};
	let mut writer = begin();
	writer.push( &contents( 2500 ) ).unwrap();
	assert_eq!( ( host.records() , host.on_disk() ) , ( 1 , 1 ) );
	drop( writer );
	assert_eq!( ( host.records() , host.on_disk() ) , ( 0 , 0 ) );
	assert_eq!(
		host.write(
			"lambda one" ,
			&json!( { "collection": "cards" , "doc": "a" , "name": "a/b" } ) ,
			b""
		)
		.unwrap_err() ,
		"bad_input"
	);
	// Without a place for the contents, such as in a request to the API.
	assert_eq!( code( host.send_as( "lambda one" , "files.start" , &input ) ) , "not_supported" );

	let own = Own::new( 2500 );
	host.upload( &own , &own.start( "a" ) );
	let ( _ , beside ) = host.with_bytes( "lambda one" , "files.read" , &named( own.id ) , b"" );
	let Some( Beside::Reader( reader ) ) = beside else { panic!( "nothing reads the file" ) };
	let mut writer = begin();
	reader.read( 0 ).unwrap();
	// The call is over.
	host.ending.end();
	assert_eq!( code_of( &reader.read( 1 ).unwrap_err() ) , "key_expired" );
	assert_eq!( code_of( &writer.push( &contents( 2500 ) ).unwrap_err() ) , "key_expired" );
	drop( writer );
	assert_eq!( ( host.records() , host.on_disk() ) , ( 1 , 1 ) );
}

#[ test ]
fn how_much_fits() {
	let mut host = Host::new();
	let create = json!( { "collection": "cards" , "id": "a" , "data": {} } );
	// Each change counts 1000 besides what it says.
	host.people.limit_test_storage( OTHER , 7000 );
	host.send_as( "page other" , "docs.create" , &create ).unwrap();
	let input = json!( { "collection": "cards" , "doc": "a" , "name": "b" } );
	let write = |host: &Host , size: usize| host.write( "lambda other" , &input , &contents( size ) );
	write( &host , 3000 ).unwrap();
	assert_eq!( write( &host , 2001 ).unwrap_err() , "storage_full" );
	let start = |size: usize| Own::new( size ).start( "a" );
	let failure = host.send_as( "page other" , "files.start" , &start( 2001 ) ).unwrap_err();
	assert_eq!( ( failure.status , &*failure.code ) , ( 507 , "storage_full" ) );
	// What is begun counts too, and so do the notes that undo needs.
	host.send_as( "page other" , "files.start" , &start( 1300 ) ).unwrap();
	assert_eq!( write( &host , 701 ).unwrap_err() , "storage_full" );
	write( &host , 500 ).unwrap();
	// The owner has no such limit.
	host.card( "own" , &json!( {} ) );
	let own = Own::new( 6000 );
	host.upload( &own , &own.start( "own" ) );

	// Files stop first, and docs are still saved.
	let left = used( host.folder.path() ).unwrap() * 100 / 97;
	host.limit_disk( left );
	assert_eq!( code( host.send( "files.start" , &Own::new( 10 ).start( "own" ) ) ) , "out_of_space" );
	let more = json!( { "collection": "cards" , "doc": "own" , "name": "b" } );
	assert_eq!( host.write( "lambda one" , &more , b"abc" ).unwrap_err() , "out_of_space" );
	host.card( "still" , &json!( {} ) );
	assert!( host.download( &own ) == own.bytes );
	host.send( "files.delete" , &named( own.id ) ).unwrap();
}

#[ test ]
fn what_nobody_needs_is_deleted() {
	let host = Host::new();
	host.card( "a" , &json!( {} ) );
	let ( own , begun , old ) = ( Own::new( 10 ) , Own::new( 10 ) , Own::new( 10 ) );
	host.upload( &own , &own.start( "a" ) );
	for one in [ &begun , &old ] {
		host.send( "files.start" , &one.start( "a" ) ).unwrap();
	}
	let folder = instance_dir( host.folder.path() , host.instance.id ).join( "files" );
	fs::write( folder.join( Uuid::random().to_string() ) , "left over" ).unwrap();
	let age = |tx: &crate::store::WriteTx| {
		let mut record: Value = tx.get( FILES , old.id.as_bytes() )?.unwrap();
		record[ "touched_at" ] = "2026-01-01T00:00:00Z".into();
		tx.put( FILES , old.id.as_bytes() , &record )
	};
	host.instance.database.update( age ).unwrap();
	let settings = attached::Settings {
		data_dir: host.folder.path().to_owned() ,
		space: Space::new( host.folder.path() , GB , Arc::new( ProcessRunner::default() ) ) ,
		piece: 1000 ,
		uploads: Duration::from_secs( 60 ) ,
	};
	Attached::new( settings , Arc::clone( &host.people ) ).unwrap().sweep( &host.instance ).unwrap();
	assert_eq!( ( host.records() , host.on_disk() ) , ( 2 , 2 ) );
	assert!( host.download( &own ) == own.bytes );
	host.send( "files.arrived" , &named( begun.id ) ).unwrap();
}

/// A small copy that is on its way when its original goes cannot arrive any more.
#[ test ]
fn a_small_copy_that_is_late() {
	let host = Host::new();
	host.card( "a" , &json!( {} ) );
	let own = Own::new( 10 );
	host.upload( &own , &own.start( "a" ) );
	let input = json!( {
		"collection": "cards" , "doc": "a" , "name": "s" , "copy_of": own.id.to_string() , "copy": "small" ,
	});
	host.write( "lambda one" , &input , &contents( 5 ) ).unwrap();
	let ( outcome , beside ) = host.with_bytes( "lambda one" , "files.start" , &input , b"" );
	outcome.unwrap();
	let Some( Beside::Writer( mut writer ) ) = beside else { panic!( "nothing takes the file" ) };
	writer.push( &contents( 6 ) ).unwrap();
	let mut for_good = named( own.id );
	for_good[ "for_good" ] = true.into();
	host.send( "files.delete" , &for_good ).unwrap();
	assert_eq!( host.records() , 1 );
	assert_eq!( code_of( &writer.finish().unwrap_err() ) , "no_file" );
	assert_eq!( ( host.records() , host.on_disk() ) , ( 0 , 0 ) );
}

/// The host has no key of these. New files get another key each time a device gives the doc one,
/// and those of the older files go along. A lambda that has the doc's key opens all of them.
#[ test ]
fn files_of_sealed_docs() {
	let docs = Docs3::new();
	let host = &docs.shell.host;
	let doc_key = &docs.keys[ &A ].0;
	let before = DocKey::read( vec![ 9; 32 ] ).unwrap();
	let [ old , files ] = [ &before , doc_key ].map( FilesKey::of );
	let own = Own::new( 2500 );
	// A device saved it with another key, attached the file, and then gave it the one it has.
	let put = |revision: u64 , key: &DocKey , older: &[ FilesKey ]| {
		let body = seal_body( key , A , revision , b"{}" );
		let keys = if older.is_empty() { Vec::new() } else { wrap_files_keys( key , A , older ) };
		let signer = &docs.shell.key;
		let change =
			docs.shell.with_files( signer , 2 , ONE , "cards" , "a" , A , revision , false , body , &keys );
		code( docs.shell.send_as( "page one" , &change ) )
	};
	assert_eq!( put( 2 , &before , &[] ) , "" );
	let mut start = json!( {
		"collection": "cards" , "doc": "a" , "id": own.id.to_string() , "size": 2500 ,
		"info": own.info( "a.txt" ) , "key": text( &wrap_file_key( &old , A , own.id , &own.key ) ) ,
	});
	for revision in [ None , Some( 1 ) , Some( 3 ) ] {
		start[ "revision" ] = revision.into();
		assert_eq!( code( host.send( "files.start" , &start ) ) , "changed" );
	}
	start[ "revision" ] = 2.into();
	let last = docs.shell.changes( "" );
	let last = last[ "next" ].as_str().unwrap();
	host.send( "files.start" , &start ).unwrap();
	// The other devices hear of it.
	let changes = docs.shell.changes( last );
	assert_eq!( changes[ "items" ].as_array().unwrap().len() , 1 );
	assert_eq!( changes[ "items" ][ 0 ][ "sealed" ][ "new_files" ] , true );
	for ( at , piece ) in own.pieces().iter().enumerate() {
		host.piece( own.id , at , piece ).unwrap();
	}
	host.send( "files.finish" , &named( own.id ) ).unwrap();
	let shown = host.send( "files.details" , &named( own.id ) ).unwrap();
	assert_eq!( ( &shown[ "key" ] , shown.get( "file_key" ) ) , ( &start[ "key" ] , None ) );
	assert_eq!( shown[ "older_keys" ] , 0 );
	assert!( host.download( &own ) == own.bytes );

	// The next write has to have the key of that file along, and no other number of them.
	assert_eq!( put( 3 , doc_key , &[] ) , "changed" );
	assert_eq!( put( 3 , doc_key , &[ old.clone() , old.clone() ] ) , "changed" );
	assert_eq!( put( 3 , doc_key , slice::from_ref( &old ) ) , "" );
	// Without new files it stays at that.
	assert_eq!( put( 4 , doc_key , &[ old.clone() , files.clone() ] ) , "changed" );
	for revision in 4..=100 {
		assert_eq!( put( revision , doc_key , slice::from_ref( &old ) ) , "" );
	}

	assert_eq!( host.read_as( "lambda one" , &named( own.id ) ).unwrap_err() , "no_key" );
	docs.start();
	let ( about , bytes ) = host.read_as( "lambda one" , &named( own.id ) ).unwrap();
	assert!( bytes == own.bytes && about[ "name" ] == "a.txt" );
	// What the lambda changes keeps the keys, and it signs them too.
	let set = json!( { "collection": "cards" , "id": "a" , "fields": { "n": 5 } } );
	host.send_as( "lambda one" , "docs.set" , &set ).unwrap();
	let input = json!( { "collection": "cards" , "doc": "a" , "name": "made" } );
	let made = host.write( "lambda one" , &input , &contents( 1500 ) ).unwrap();
	let changes = docs.shell.changes( "" );
	let items = changes[ "items" ].as_array().unwrap();
	let sealed = &items.iter().find( |item| item[ "id" ] == "a" ).unwrap()[ "sealed" ];
	let found = unwrap_files_keys( doc_key , A , &raw( &sealed[ "files_keys" ] ) ).unwrap();
	assert!( found == [ old ] && sealed[ "new_files" ] == true );
	let id: Uuid = made[ "id" ].as_str().unwrap().parse().unwrap();
	let shown = host.send( "files.details" , &named( id ) ).unwrap();
	assert_eq!( shown[ "older_keys" ] , 1 );
	let key = unwrap_file_key( &files , A , id , &raw( &shown[ "key" ] ) ).unwrap();
	assert_eq!( key.id() , id );
	assert!( host.download( &Own { key , id , bytes: contents( 1500 ) } ) == contents( 1500 ) );

	// It may only read this one, and has no key of the third.
	let input = |doc: &str| json!( { "collection": "cards" , "doc": doc , "name": "x" } );
	assert_eq!( host.write( "lambda one" , &input( "b" ) , b"" ).unwrap_err() , "not_allowed" );
	assert_eq!( host.write( "lambda one" , &input( "c" ) , b"" ).unwrap_err() , "no_key" );
	assert!( docs.keys.contains_key( &B ) );
	// Once a device gave the doc another key, the lambda opens and attaches nothing there.
	let other = DocKey::read( vec![ 8; 32 ] ).unwrap();
	assert_eq!( put( 102 , &other , &[ FilesKey::of( &before ) , files ] ) , "" );
	assert_eq!( host.read_as( "lambda one" , &named( own.id ) ).unwrap_err() , "no_key" );
	assert_eq!( host.write( "lambda one" , &input( "a" ) , b"" ).unwrap_err() , "no_key" );
	// Deleting it for good on a device takes its files along.
	let body = seal_body( &other , A , 103 , b"{}" );
	let keys = wrap_files_keys( &other , A , &[ FilesKey::of( &before ) , FilesKey::of( doc_key ) ] );
	let signer = &docs.shell.key;
	let gone = docs.shell.with_files( signer , 2 , ONE , "cards" , "a" , A , 103 , true , body , &keys );
	docs.shell.send_as( "page one" , &gone ).unwrap();
	assert_eq!( ( host.records() , host.on_disk() ) , ( 2 , 2 ) );
	host.send( "docs.purge" , &json!( { "collection": "cards" , "id": "a" } ) ).unwrap();
	assert_eq!( ( host.records() , host.on_disk() ) , ( 0 , 0 ) );
}
