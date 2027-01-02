//! Collections that only some lambdas write: who changes what there, and who learns of what.

use super::*;
use crate::collections::Collection;
use crate::live::Place;

pub( super ) const ROOK: Uuid = Uuid( [ 70; 16 ] );
pub( super ) const ROOK_NAME: &str = "games/lambdas/rook";
pub( super ) const CROW: Uuid = Uuid( [ 71; 16 ] );

const TEXT: &str = "name: tables\nnew_docs: {encryption: host-readable, seen_by: nobody}\nwritten_by: [games/lambdas/rook]\n";
const OPEN: &str = "name: tables\nnew_docs: {encryption: host-readable}\n";

fn find( name: &str ) -> Option<Uuid> {
	( name == ROOK_NAME ).then_some( ROOK )
}

fn with( text: &str ) -> Host {
	let host = Host::new();
	host.instance.collections.add( text , &host.instance.database ).unwrap();
	host.instance.collections.find_writers( &host.instance.database , find ).unwrap();
	host
}

fn tables() -> Host {
	with( TEXT )
}

impl Host {
	fn table( &self ) -> Arc<Collection> {
		self.instance.collections.find( "tables" ).unwrap()
	}

	fn on_table( &self , key: &str , verb: &str , more: &Value ) -> Result<Value , Failure> {
		let mut input = json!( { "collection": "tables" } );
		input.as_object_mut().unwrap().extend( more.as_object().unwrap().clone() );
		self.send_as( key , verb , &input )
	}

	fn deal( &self , id: &str , seen_by: &Value ) -> Value {
		let more =
			json!( { "id": id , "data": { "n": 1 , "secret": "ace" } , "seen_by": seen_by } );
		self.on_table( "rook one" , "docs.create" , &more ).unwrap()
	}

	/// Changes who writes there, as the settings screen does.
	fn change_to( &self , text: &str ) -> Result<Arc<Collection>> {
		let settings = Settings {
			data_dir: self.folder.path().to_owned() ,
			space: Space::new( self.folder.path() , GB , Arc::new( ProcessRunner::default() ) ) ,
			limits: LIMITS ,
			time: LONGEST ,
		};
		let docs = Docs::new( settings , Arc::clone( &self.people ) );
		let new = docs.change_writers( &self.instance , &self.table() , text , Some( ONE ) )?;
		self.instance.collections.find_writers( &self.instance.database , find )?;
		Ok( new.unwrap() )
	}

	fn meta( &self , id: &str ) -> Meta {
		let collection = self.table().id;
		self.instance
			.database
			.view( |tx| super::super::find( tx , &self.instance , collection , id ) )
			.unwrap()
			.unwrap()
			.1
	}

	fn can( &self , account: Uuid , doc: &Value ) -> Option<Can> {
		let place = Place::Doc {
			collection: self.table().id ,
			doc: doc.as_str().unwrap().parse().unwrap() ,
		};
		open_place( &Reach::nothing( self.instance.id , account ) , &self.instance , &place ).unwrap()
	}
}

#[ test ]
fn nobody_but_the_listed_lambda_changes_anything() {
	let host = tables();
	host.deal( "a" , &json!( [ ONE.to_string() ] ) );
	host.deal( "gone" , &json!( "maker" ) );
	host.on_table( "rook one" , "docs.set" , &json!( { "id": "a" , "fields": { "n": 2 } } ) ).unwrap();
	host.on_table( "rook one" , "docs.delete" , &json!( { "id": "gone" } ) ).unwrap();
	let changes = [
		( "docs.create" , json!( { "id": "b" , "data": {} } ) ) ,
		( "docs.set" , json!( { "id": "a" , "fields": { "n": 3 } } ) ) ,
		( "docs.set" , json!( { "id": "new" , "fields": { "n": 3 } , "create": true } ) ) ,
		( "docs.replace" , json!( { "id": "a" , "data": {} } ) ) ,
		( "docs.remove" , json!( { "id": "a" , "fields": [ "n" ] } ) ) ,
		( "docs.delete" , json!( { "id": "a" } ) ) ,
		( "docs.add_to_number" , json!( { "id": "a" , "field": "n" , "by": 1 } ) ) ,
		( "docs.add_to_list" , json!( { "id": "a" , "field": "l" , "items": [ 1 ] } ) ) ,
		( "docs.remove_from_list" , json!( { "id": "a" , "field": "l" , "items": [ 1 ] } ) ) ,
		( "docs.restore" , json!( { "id": "gone" } ) ) ,
		( "docs.purge" , json!( { "id": "gone" } ) ) ,
		( "docs.purge" , json!( { "all": true } ) ) ,
	];
	// The owner, somebody else, a lambda that is not listed, one that a script called, and a script.
	for key in
		[ "page one" , "page other" , "crow one" , "run one" , "lambda one" , "helper one" , "key one" ]
	{
		for ( verb , more ) in &changes {
			let failure = host.on_table( key , verb , more ).unwrap_err();
			assert_eq!( failure.code , "only_lambdas" , "{key} {verb}" );
			assert_eq!( failure.status , 403 );
		}
		let mut one = json!( { "collection": "tables" } );
		one.as_object_mut().unwrap().extend( changes[ 1 ].1.as_object().unwrap().clone() );
		let batch = json!( { "changes": [ { "verb": "docs.set" , "input": one } ] } );
		assert_eq!(
			host.send_as( key , "docs.batch" , &batch ).unwrap_err().code ,
			"only_lambdas" ,
			"{key}"
		);
	}
	let go_back = json!( { "id": "a" , "revision": 1 } );
	assert_eq!(
		host.on_table( "page one" , "docs.go_back" , &go_back ).unwrap_err().code ,
		"only_lambdas"
	);
	assert_eq!(
		host.on_table( "page one" , "docs.get" , &json!( { "id": "a" } ) ).unwrap()[ "data" ][ "n" ] ,
		2
	);
	// Another lambda that gets the name later is not the one that was listed.
	host.instance.collections.find_writers( &host.instance.database , |_| Some( CROW ) ).unwrap();
	assert!( host.table().is_writer( ROOK ) && !host.table().is_writer( CROW ) );
}

#[ test ]
fn a_hidden_doc_shows_nowhere() {
	let host = tables();
	let hidden = host.deal( "hidden" , &json!( "nobody" ) );
	let shown = host.deal( "shown" , &json!( [ OTHER.to_string() ] ) );
	assert!( host.meta( "hidden" ).list.is_none() );
	for key in [ "page one" , "crow one" , "key one" ] {
		let get = host.on_table( key , "docs.get" , &json!( { "id": "hidden" } ) ).unwrap_err();
		assert_eq!( get.code , "not_found" , "{key}" );
		for verb in [ "docs.list" , "docs.trash" ] {
			let items = host.on_table( key , verb , &json!( {} ) ).unwrap()[ "items" ].take();
			assert_eq!( items , json!( [] ) , "{key} {verb}" );
		}
		let query = host.on_table( key , "docs.query" , &json!( { "count": true } ) ).unwrap();
		assert_eq!( query[ "items" ] , json!( [] ) , "{key}" );
		assert!( !query.to_string().contains( "hidden" ) );
	}
	let doc = host.on_table( "page other" , "docs.get" , &json!( { "id": "shown" } ) ).unwrap();
	assert_eq!( doc[ "data" ][ "secret" ] , "ace" );
	assert_eq!( doc[ "through" ] , ROOK_NAME );
	assert!( doc.get( "owner" ).is_none() && doc.get( "by" ).is_none() , "{doc}" );
	let history = host.send_as( "page one" , "actions.list" , &json!( {} ) ).unwrap().to_string();
	assert!( !history.contains( "hidden" ) && !history.contains( "shown" ) , "{history}" );
	assert_eq!( host.can( ONE , &hidden[ "uuid" ] ) , None );
	assert_eq!( host.can( OTHER , &shown[ "uuid" ] ) , Some( Can::Read ) );
	// Who can read it learns which lambda changed it, and not who called that.
	let history = host.send_as( "page other" , "actions.list" , &json!( {} ) ).unwrap();
	let one = &history[ "items" ][ 0 ];
	assert_eq!( ( &one[ "through" ] , &one[ "account" ] ) , ( &json!( ROOK_NAME ) , &Value::Null ) );
	assert_eq!( one[ "doc_count" ] , 1 );
	// The lambda reads all of it, whoever called it.
	let all = host.on_table( "rook other" , "docs.list" , &json!( {} ) ).unwrap();
	assert_eq!( all[ "items" ].as_array().unwrap().len() , 2 );
	// It is told that the ID is taken, and a person is told no more than that only lambdas write.
	let again = json!( { "id": "hidden" , "data": {} } );
	assert_eq!( host.on_table( "rook one" , "docs.create" , &again ).unwrap_err().code , "id_taken" );
}

#[ test ]
fn a_lambda_says_who_reads_and_who_sends() {
	let host = tables();
	let made = host.deal( "a" , &json!( "nobody" ) );
	let share = |more: Value| {
		let mut input = json!( { "id": "a" } );
		input.as_object_mut().unwrap().extend( more.as_object().unwrap().clone() );
		host.on_table( "rook one" , "docs.share" , &input )
	};
	let doc = &made[ "uuid" ];
	let both = json!( [ ONE.to_string() , OTHER.to_string() ] );
	share( json!( { "seen_by": both , "can_send": [ ONE.to_string() ] } ) ).unwrap();
	assert_eq!( ( host.can( ONE , doc ) , host.can( OTHER , doc ) ) , ( Some( Can::Add ) , Some( Can::Read ) ) );
	share( json!( { "can_send": "readers" } ) ).unwrap();
	assert_eq!( host.can( OTHER , doc ) , Some( Can::Add ) );
	share( json!( { "seen_by": [ OTHER.to_string() ] } ) ).unwrap();
	assert_eq!( ( host.can( ONE , doc ) , host.can( OTHER , doc ) ) , ( None , Some( Can::Add ) ) );
	// What is in it stays as it was.
	let now = host.on_table( "page other" , "docs.get" , &json!( { "id": "a" } ) ).unwrap();
	assert_eq!( now[ "data" ] , json!( { "n": 1 , "secret": "ace" } ) );
	for ( wrong , field ) in [
		( json!( { "can_send": [ ONE.to_string() ] } ) , "can_send" ) ,
		( json!( { "can_send": "everyone" } ) , "can_send" ) ,
		( json!( { "seen_by": "readers" } ) , "seen_by" ) ,
		( json!( { "seen_by": [ FOUR.to_string() ] } ) , "seen_by" ) ,
		( json!( { "seen_by": [ "No such group" ] } ) , "seen_by" ) ,
	] {
		let failure = share( wrong ).unwrap_err();
		assert_eq!( failure.code , "bad_input" );
		assert_eq!( failure.details[ "field" ].to_string() , format!( "{field:?}" ) );
	}
	share( json!( { "seen_by": "nobody" } ) ).unwrap();
	assert_eq!( host.can( OTHER , doc ) , None );
	// A page cannot ask the host for it, whatever it is called there.
	assert!( host.on_table( "page one" , "docs.share" , &json!( { "id": "a" } ) ).is_err() );
}

#[ test ]
fn it_counts_for_the_collection_and_not_for_a_person() {
	let host = with( &format!( "{TEXT}storage: 2KB\n" ) );
	let big = json!( { "data": { "t": "x".repeat( 700 ) } } );
	host.on_table( "rook one" , "docs.create" , &big ).unwrap();
	host.on_table( "rook other" , "docs.create" , &big ).unwrap();
	let failure = host.on_table( "rook one" , "docs.create" , &big ).unwrap_err();
	assert_eq!( failure.status , 507 );
	assert_eq!( failure.code , "collection_full" );
	let own = |account| {
		host.instance.database.view( |tx| crate::docs::size_of_docs( tx , account ) ).unwrap().0
	};
	assert_eq!( ( own( ONE ) , own( OTHER ) ) , ( 0 , 0 ) );
	assert!( own( host.table().id ) > 1400 );
}

#[ test ]
fn docs_change_hands_with_the_settings() {
	let host = with( OPEN );
	for ( key , id ) in [ ( "page one" , "mine" ) , ( "page other" , "theirs" ) ] {
		host.on_table( key , "docs.create" , &json!( { "id": id , "data": { "n": 1 } } ) ).unwrap();
	}
	host.change_to( TEXT ).unwrap();
	let id = host.table().id;
	assert_eq!( ( host.meta( "mine" ).owner , host.meta( "mine" ).maker ) , ( id , Some( ONE ) ) );
	// Whoever had one still reads it, and nobody else does.
	assert!( host.on_table( "page one" , "docs.get" , &json!( { "id": "mine" } ) ).is_ok() );
	assert!( host.on_table( "page one" , "docs.get" , &json!( { "id": "theirs" } ) ).is_err() );
	let set = json!( { "id": "mine" , "fields": { "n": 2 } } );
	assert_eq!( host.on_table( "page one" , "docs.set" , &set ).unwrap_err().code , "only_lambdas" );
	host.on_table( "rook other" , "docs.set" , &set ).unwrap();
	// One of a person who is not there any more.
	let made = json!( { "id": "nobodys" , "data": {} , "seen_by": [ OTHER.to_string() ] } );
	host.on_table( "rook three" , "docs.create" , &made ).unwrap();
	host.change_to( OPEN ).unwrap();
	assert_eq!( host.meta( "mine" ).owner , ONE );
	assert_eq!( host.meta( "theirs" ).owner , OTHER );
	assert_eq!( host.meta( "nobodys" ).owner , ONE );
	let back = host.meta( "mine" );
	assert!( back.maker.is_none() && back.through.is_none() && back.senders.is_none() );
	assert!( back.list.is_none() );
	host.on_table( "page one" , "docs.set" , &set ).unwrap();
	assert!( host.on_table( "page other" , "docs.get" , &json!( { "id": "nobodys" } ) ).is_ok() );
}

#[ test ]
fn whoever_manages_it_brings_a_doc_back_unread() {
	let host = tables();
	host.deal( "a" , &json!( "nobody" ) );
	host.on_table( "rook one" , "docs.delete" , &json!( { "id": "a" } ) ).unwrap();
	let settings = Settings {
		data_dir: host.folder.path().to_owned() ,
		space: Space::new( host.folder.path() , GB , Arc::new( ProcessRunner::default() ) ) ,
		limits: LIMITS ,
		time: LONGEST ,
	};
	let docs = Docs::new( settings , Arc::clone( &host.people ) );
	let input = Input::from( Object::new() );
	let found = docs.written_trash( &host.instance , &host.table() , &input ).unwrap().to_string();
	assert!( found.contains( ROOK_NAME ) && !found.contains( "ace" ) , "{found}" );
	docs.restore_written( &host.instance , &host.table() , "a" ).unwrap();
	assert!( host.on_table( "page one" , "docs.get" , &json!( { "id": "a" } ) ).is_err() );
	let doc = host.on_table( "rook one" , "docs.get" , &json!( { "id": "a" } ) ).unwrap();
	assert_eq!( doc[ "data" ][ "secret" ] , "ace" );
	// Elsewhere everybody does that alone.
	let cards = host.instance.collections.find( "cards" ).unwrap();
	assert!( docs.restore_written( &host.instance , &cards , "a" ).is_err() );
}

#[ test ]
fn no_undo_of_docs_reaches_it() {
	let host = tables();
	host.card( "card" , &json!( { "n": 1 } ) );
	host.deal( "a" , &json!( "maker" ) );
	let next = host.send( "actions.next" , &json!( { "direction": "undo" } ) ).unwrap().to_string();
	assert!( !next.contains( "ace" ) , "{next}" );
	host.send( "actions.undo" , &json!( {} ) ).unwrap();
	assert!( host.on_table( "page one" , "docs.get" , &json!( { "id": "a" } ) ).is_ok() );
}

#[ test ]
fn files_follow_the_same_rule() {
	let host = with( &format!( "{TEXT}storage: 5KB\n" ) );
	host.deal( "a" , &json!( [ ONE.to_string() ] ) );
	let own = files::Own::new( 10 );
	let mut start = own.start( "a" );
	start[ "collection" ] = "tables".into();
	assert_eq!( host.send( "files.start" , &start ).unwrap_err().code , "only_lambdas" );
	let input = json!( { "collection": "tables" , "doc": "a" , "name": "b" , "type": "a/b" } );
	for key in [ "crow one" , "run one" ] {
		assert_eq!( host.write( key , &input , b"some" ).unwrap_err() , "only_lambdas" , "{key}" );
	}
	let made = host.write( "rook other" , &input , b"some" ).unwrap();
	// Whoever reads the doc reads its files too, and deletes none of them.
	let file = json!( { "file": made[ "id" ] } );
	assert_eq!( host.read_as( "run one" , &file ).unwrap().1 , b"some" );
	assert!( host.read_as( "run other" , &file ).is_err() );
	for verb in [ "files.delete" , "files.rename" ] {
		let mut input = file.clone();
		input[ "name" ] = "c".into();
		assert_eq!(
			host.send_as( "run one" , verb , &input ).unwrap_err().code ,
			"only_lambdas" ,
			"{verb}"
		);
	}
	assert_eq!( host.write( "rook one" , &input , &[ 7; 6000 ] ).unwrap_err() , "collection_full" );
	host.send_as( "rook one" , "files.delete" , &file ).unwrap();
}
