//! Old copies, the trash, and docs that delete themselves.

use super::sealed::{ A , B , Shell };
use super::*;
use crate::store::{ COPIES , COPY_BODY , DOC_BODY , DOC_CHANGES , TO_DELETE };

const DAY: Duration = Duration::from_secs( 24 * 60 * 60 );

impl Host {
	/// The module that tidies up, over the same data.
	pub( super ) fn docs( &self ) -> Arc<Docs> {
		let space = Space::new( self.folder.path() , GB , Arc::new( ProcessRunner::default() ) );
		let data_dir = self.folder.path().to_owned();
		let settings = Settings { data_dir , space , limits: LIMITS , time: LONGEST };
		Docs::new( settings , Arc::clone( &self.people ) )
	}

	fn sweep( &self , after: Duration ) {
		self.docs().sweep( &self.instance , Timestamp::now() + after ).unwrap();
	}

	/// Lets every save of the cards become an old copy.
	fn join_nothing( &self ) {
		let old = self.instance.collections.find( "cards" ).unwrap();
		let text = "name: cards\nnew_docs: {encryption: host-readable}\njoin_saves: 0s\n";
		self.instance.collections.change( &old , text , &self.instance.database ).unwrap().unwrap();
	}

	fn count( &self , bucket: crate::store::Bucket ) -> usize {
		self.instance.database.view( |tx| tx.places( bucket , &[] , None , usize::MAX ) ).unwrap().len()
	}

	fn trash( &self , caller: &str , collection: &str ) -> Vec<Value> {
		let input = json!( { "collection": collection } );
		let mut found = self.send_as( caller , "docs.trash" , &input ).unwrap();
		found[ "items" ].take().as_array().unwrap().clone()
	}
}

fn at( id: &str ) -> Value {
	json!( { "collection": "cards" , "id": id } )
}

fn set( id: &str , number: u64 ) -> Value {
	json!( { "collection": "cards" , "id": id , "fields": { "n": number } } )
}

#[ test ]
fn a_doc_goes_and_comes_back() {
	let host = Host::new();
	host.card( "a" , &json!( { "n": 1 } ) );
	host.send( "docs.delete" , &at( "a" ) ).unwrap();
	assert_eq!( code( host.send( "docs.get" , &at( "a" ) ) ) , "not_found" );
	assert_eq!( code( host.send( "docs.delete" , &at( "a" ) ) ) , "not_found" );
	let gone = host.trash( "page one" , "cards" );
	assert_eq!( ( gone.len() , &gone[ 0 ][ "data" ] ) , ( 1 , &json!( { "n": 1 } ) ) );
	let deleted = &gone[ 0 ][ "deleted" ];
	assert_eq!( deleted[ "by" ] , ONE.to_string() );
	let time = |name: &str| deleted[ name ].as_str().unwrap().parse::<Timestamp>().unwrap();
	assert!( time( "until" ) > time( "at" ) + 29 * DAY );
	// Nobody else sees it or brings it back.
	assert_eq!( host.trash( "page other" , "cards" ) , [ Value::Null; 0 ] );
	for verb in [ "docs.restore" , "docs.purge" ] {
		assert_eq!( code( host.send_as( "page other" , verb , &at( "a" ) ) ) , "not_found" , "{verb}" );
	}

	assert_eq!( host.send( "docs.restore" , &at( "a" ) ).unwrap()[ "revision" ] , 3 );
	assert_eq!( host.data( "a" ) , json!( { "n": 1 } ) );
	assert_eq!( code( host.send( "docs.restore" , &at( "a" ) ) ) , "not_found" );
	host.send( "docs.set" , &set( "a" , 2 ) ).unwrap();
	host.send( "docs.delete" , &at( "a" ) ).unwrap();
	assert_eq!( host.trash( "page one" , "cards" )[ 0 ][ "data" ] , json!( { "n": 2 } ) );

	// For good, and then the ID is free.
	assert_eq!( host.send( "docs.purge" , &at( "a" ) ).unwrap() , json!( { "purged": 1 } ) );
	assert_eq!( host.trash( "page one" , "cards" ) , [ Value::Null; 0 ] );
	assert_eq!( ( host.count( COPIES ) , host.count( COPY_BODY ) , host.count( TO_DELETE ) ) , ( 0 , 0 , 0 ) );
	for verb in [ "docs.restore" , "docs.purge" ] {
		let failure = host.send( verb , &at( "a" ) ).unwrap_err();
		assert_eq!( ( failure.status , &*failure.code ) , ( 410 , "gone_for_good" ) , "{verb}" );
	}
	host.card( "a" , &json!( { "n": 9 } ) );
	assert_eq!( host.data( "a" ) , json!( { "n": 9 } ) );
	assert_eq!( host.reopen().data( "a" ) , json!( { "n": 9 } ) );
}

#[ test ]
fn a_sealed_doc_goes_and_comes_back() {
	let shell = Shell::new();
	let put = |doc: Uuid , revision: u64 , deleted: bool , restore: bool| {
		let size = if deleted { 2 } else { 20 };
		let mut change =
			shell.signed( &shell.key , 2 , ONE , "cards" , "a" , doc , revision , deleted , size );
		change.input[ "restore" ] = restore.into();
		let body = change.input[ "body" ].clone();
		( code( shell.send_as( "page one" , &change ) ) , body )
	};
	let done = |doc , revision , deleted , restore| {
		let ( code , body ) = put( doc , revision , deleted , restore );
		assert_eq!( code , "" , "{revision}" );
		body
	};
	assert_eq!( put( A , 1 , false , true ).0 , "not_found" );
	done( A , 1 , false , false );
	let last = done( A , 2 , false , false );
	assert_eq!( put( A , 3 , false , true ).0 , "not_found" );
	done( A , 3 , true , false );
	// The state comes with its own signature, and the shell checks it as any other.
	let gone = shell.host.trash( "page one" , "cards" );
	assert_eq!( ( &gone[ 0 ][ "revision" ] , &gone[ 0 ][ "sealed" ][ "body" ] ) , ( &json!( 2 ) , &last ) );
	assert_eq!( code( shell.host.send( "docs.restore" , &at( "a" ) ) ) , "end_to_end" );
	assert_eq!( put( A , 4 , false , false ).0 , "not_found" );
	done( A , 4 , false , true );
	done( A , 5 , true , false );
	shell.host.send( "docs.purge" , &at( "a" ) ).unwrap();
	// That it was deleted stays, with its signature.
	let changes = shell.changes( "" );
	let item = &changes[ "items" ][ 0 ];
	assert_eq!( ( &item[ "revision" ] , &item[ "deleted" ] ) , ( &json!( 5 ) , &json!( true ) ) );
	assert!( item[ "sealed" ][ "signature" ].is_string() );
	assert_eq!( put( A , 6 , false , true ).0 , "not_found" );
	assert_eq!( put( A , 1 , false , false ).0 , "bad_input" );
	done( B , 1 , false , false );
	assert_eq!( shell.changes( "" )[ "items" ].as_array().unwrap().len() , 2 );
}

#[ test ]
fn old_copies() {
	let host = Host::new();
	host.card( "a" , &json!( { "n": 0 } ) );
	host.send( "docs.set" , &set( "a" , 1 ) ).unwrap();
	// What one person saves in a short time is one change.
	assert_eq!( host.count( COPIES ) , 0 );
	host.join_nothing();
	for number in 2..=5 {
		host.send( "docs.set" , &set( "a" , number ) ).unwrap();
	}
	let copies = |more: Value| {
		let mut input = at( "a" );
		input.as_object_mut().unwrap().extend( more.as_object().unwrap().clone() );
		host.send( "docs.copies" , &input )
	};
	let numbers = |answer: &Value| -> Vec<u64> {
		let items = answer[ "items" ].as_array().unwrap().iter();
		items.map( |one| one[ "data" ][ "n" ].as_u64().unwrap() ).collect()
	};
	let all = copies( json!( {} ) ).unwrap();
	assert_eq!( ( numbers( &all ) , &all[ "next" ] ) , ( vec![ 4 , 3 , 2 , 1 ] , &Value::Null ) );
	assert_eq!( all[ "items" ][ 0 ][ "by" ] , ONE.to_string() );
	assert_eq!( numbers( &copies( json!( { "before": 4 } ) ).unwrap() ) , [ 2 , 1 ] );
	assert_eq!( numbers( &copies( json!( { "revision": 3 } ) ).unwrap() ) , [ 2 ] );
	assert_eq!( code( copies( json!( { "revision": 1 } ) ) ) , "not_found" );
	assert_eq!( code( host.send_as( "page other" , "docs.copies" , &at( "a" ) ) ) , "not_found" );

	let mut back = at( "a" );
	back[ "revision" ] = 3.into();
	assert_eq!( code( host.send_as( "page other" , "docs.go_back" , &back ) ) , "not_found" );
	assert_eq!( host.send( "docs.go_back" , &back ).unwrap()[ "revision" ] , 7 );
	assert_eq!( host.data( "a" ) , json!( { "n": 2 } ) );
	// That is a change too, so it can be taken back.
	assert_eq!( numbers( &copies( json!( {} ) ).unwrap() ) , [ 5 , 4 , 3 , 2 , 1 ] );
	back[ "revision" ] = 1.into();
	assert_eq!( code( host.send( "docs.go_back" , &back ) ) , "not_found" );

	let cards = host.instance.collections.find( "cards" ).unwrap();
	let docs = host.docs();
	assert!( Docs::size_of_old( &host.instance , cards.id ).unwrap().0 > 0 );
	docs.thin( &host.instance , Timestamp::now() ).unwrap();
	assert_eq!( host.count( COPIES ) , 5 );
	docs.thin( &host.instance , Timestamp::now() + 1000 * DAY ).unwrap();
	assert_eq!( ( host.count( COPIES ) , host.count( COPY_BODY ) ) , ( 0 , 0 ) );
	assert_eq!( host.data( "a" ) , json!( { "n": 2 } ) );
}

#[ test ]
fn docs_that_delete_themselves() {
	let host = Host::new();
	let later = ( Timestamp::now() + 2 * DAY ).to_string();
	let mut made = at( "a" );
	( made[ "data" ] , made[ "delete_at" ] ) = ( json!( { "n": 1 } ) , later.clone().into() );
	host.send( "docs.create" , &made ).unwrap();
	assert!( host.send( "docs.get" , &at( "a" ) ).unwrap()[ "delete_at" ].is_string() );
	host.card( "b" , &json!( {} ) );
	for wrong in [ json!( "2020-01-01T00:00:00Z" ) , json!( "soon" ) , json!( 5 ) ] {
		let mut input = set( "b" , 1 );
		input[ "delete_at" ] = wrong;
		assert_eq!( code( host.send( "docs.set" , &input ) ) , "bad_input" );
	}
	let mut input = set( "b" , 1 );
	input[ "delete_at" ] = later.into();
	host.send( "docs.set" , &input ).unwrap();
	assert_eq!( host.count( TO_DELETE ) , 2 );
	input[ "delete_at" ] = Value::Null;
	host.send( "docs.set" , &input ).unwrap();
	assert_eq!( host.count( TO_DELETE ) , 1 );

	host.sweep( DAY );
	assert_eq!( host.data( "a" ) , json!( { "n": 1 } ) );
	host.sweep( 3 * DAY );
	assert_eq!( code( host.send( "docs.get" , &at( "a" ) ) ) , "not_found" );
	let gone = host.trash( "page one" , "cards" );
	assert_eq!( ( gone.len() , &gone[ 0 ][ "deleted" ][ "by" ] ) , ( 1 , &Value::Null ) );
	let changes = host.send( "docs.changes" , &json!( { "collection": "cards" } ) ).unwrap();
	let last = changes[ "items" ].as_array().unwrap().last().unwrap().clone();
	assert_eq!( ( &last[ "id" ] , &last[ "expired" ] ) , ( &json!( "a" ) , &json!( true ) ) );
	host.send( "docs.restore" , &at( "a" ) ).unwrap();
	assert_eq!( host.data( "a" ) , json!( { "n": 1 } ) );

	// The trash is emptied in time, whoever's it is.
	host.send( "docs.delete" , &at( "a" ) ).unwrap();
	host.sweep( 20 * DAY );
	assert_eq!( host.trash( "page one" , "cards" ).len() , 1 );
	host.sweep( 40 * DAY );
	assert_eq!( code( host.send( "docs.restore" , &at( "a" ) ) ) , "gone_for_good" );
	assert_eq!( ( host.count( COPIES ) , host.count( TO_DELETE ) ) , ( 0 , 0 ) );
}

#[ test ]
fn a_collection_that_forgets() {
	let host = Host::new();
	let make = |collection: &str , number: usize| {
		let id = format!( "d{number}" );
		let input = json!( { "collection": collection , "id": id , "data": { "n": number } } );
		host.send( "docs.create" , &input ).unwrap();
	};
	// More than go in one step.
	let cards = host.instance.collections.find( "cards" ).unwrap();
	for number in 0..130 {
		make( "cards" , number );
	}
	let change = |text: &str| {
		let old = host.instance.collections.find( "cards" ).unwrap();
		let text = format!( "name: cards\nnew_docs: {{encryption: host-readable}}\n{text}" );
		host.instance.collections.change( &old , &text , &host.instance.database ).unwrap().unwrap();
	};
	change( "delete_after: 2d" );
	host.sweep( DAY );
	assert_eq!( host.count( TO_DELETE ) , 0 );
	host.sweep( 3 * DAY );
	assert_eq!( host.count( TO_DELETE ) , 130 );

	// Nothing is left of one that is thrown away, not even that it was there.
	host.docs().shorten( &host.instance , &cards , ( true , true ) , Timestamp::now() + 9 * DAY ).unwrap();
	change( "delete_after: 2d\nthrowaway: true" );
	make( "cards" , 500 );
	make( "cards" , 501 );
	let records = host.count( DOC_META );
	let own = json!( { "collection": "cards" , "id": "d500" , "fields": { "n": 1 } } );
	host.send( "docs.set" , &own ).unwrap();
	host.send( "docs.delete" , &json!( { "collection": "cards" , "id": "d500" } ) ).unwrap();
	assert_eq!( host.trash( "page one" , "cards" ) , [ Value::Null; 0 ] );
	host.sweep( 3 * DAY );
	assert_eq!( host.count( DOC_META ) , records - 1 );
	assert_eq!( ( host.count( COPIES ) , host.count( COPY_BODY ) , host.count( TO_DELETE ) ) , ( 0 , 0 , 0 ) );
	assert_eq!(
		code( host.send( "docs.get" , &json!( { "collection": "cards" , "id": "d501" } ) ) ) ,
		"not_found"
	);
	assert_eq!( host.count( DOC_CHANGES ) , host.count( DOC_META ) );
}

/// Each step of a sweep is saved as a whole, so a stop in between leaves nothing half done, and
/// the next sweep goes on.
#[ test ]
fn a_sweep_that_is_stopped() {
	let host = Host::new();
	let cards = host.instance.collections.find( "cards" ).unwrap();
	for number in 0..230 {
		let id = format!( "d{number}" );
		host.card( &id , &json!( {} ) );
		host.send( "docs.delete" , &at( &id ) ).unwrap();
	}
	let end = Timestamp::now() + 40 * DAY;
	let docs = host.docs();
	let stopped = thread::scope( |scope| {
		let sweeping = scope.spawn( || docs.empty_trash( &host.instance , &cards , end , end ) );
		// It is seen only between two steps.
		let mut seen = BTreeSet::new();
		while !sweeping.is_finished() {
			let ( left , copies ) = host
				.instance
				.database
				.view( |tx| {
					let count =
						|bucket| anyhow::Ok( tx.places( bucket , &[] , None , usize::MAX )?.len() );
					anyhow::Ok( ( count( TO_DELETE )? , count( COPIES )? ) )
				} )
				.unwrap();
			assert_eq!( left , copies );
			seen.insert( left );
		}
		sweeping.join().unwrap().unwrap();
		seen
	} );
	assert!( stopped.iter().all( |left| [ 0 , 30 , 130 , 230 ].contains( left ) ) , "{stopped:?}" );
	assert_eq!( ( host.count( TO_DELETE ) , host.count( COPIES ) ) , ( 0 , 0 ) );
	assert_eq!( host.count( DOC_BODY ) , 230 );
}
