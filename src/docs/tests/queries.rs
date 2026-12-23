use super::*;
use crate::store::DOC_INDEX;

/// It has no indexes.
const PLAIN: &str = "cards";
/// It has them for `n`, `/o/x` and the words of `t`.
const INDEXED: &str = "boards";

impl Host {
	fn query( &self , collection: &str , query: &Value ) -> Result<Value , Failure> {
		self.query_as( "page one" , collection , query )
	}

	fn query_as( &self , key: &str , collection: &str , query: &Value ) -> Result<Value , Failure> {
		let mut input = query.clone();
		input[ "collection" ] = collection.into();
		self.send_as( key , "docs.query" , &input )
	}

	/// Makes many docs at once.
	fn fill( &self , collection: &str , docs: impl Iterator<Item = ( String , Value )> ) {
		let create = |( id , data )| {
			let input = json!( { "collection": collection , "id": id , "data": data } );
			json!( { "verb": "docs.create" , "input": input } )
		};
		let body = json!( { "verb": "docs.batch" , "input": { "changes": docs.map( create ).collect::<Vec<_>>() } } );
		let limits = Limits { doc: 1000 , call: GB , batch: 100_000 };
		let sent = Sent {
			body: body.to_string().into_bytes() ,
			bearer: Some( "page one".to_owned() ) ,
			..Sent::default()
		};
		dispatcher( &self.folder , &self.people , self.instance.id , &self.given , GB , limits )
			.answer( sent )
			.outcome
			.unwrap();
	}
}

fn ids( answer: &Value ) -> Vec<&str> {
	answer[ "items" ].as_array().unwrap().iter().map( |doc| doc[ "id" ].as_str().unwrap() ).collect()
}

#[ test ]
fn what_a_query_answers() {
	let host = Host::new();
	for collection in [ PLAIN , INDEXED ] {
		let docs = [
			( "a" , json!( { "n": 3 , "t": "Oat milk" , "more": 1 } ) ) ,
			( "b" , json!( { "n": 1 , "t": "Milk" } ) ) ,
			( "c" , json!( { "n": 2 } ) ) ,
			( "gone" , json!( { "n": 2 } ) ) ,
		];
		host.fill( collection , docs.map( |( id , data )| ( id.to_owned() , data ) ).into_iter() );
		host.send( "docs.delete" , &json!( { "collection": collection , "id": "gone" } ) ).unwrap();
		let theirs = json!( { "collection": collection , "id": "theirs" , "data": { "n": 5 , "t": "milk" } } );
		host.send_as( "page two" , "docs.create" , &theirs ).unwrap();

		for key in [ "page one" , "lambda one" ] {
			let query = json!( {
				"sort": [ { "field": "n" } ] , "limit": 2 , "count": true ,
				"totals": { "values": [ { "field": "n" , "give": [ "sum" ] } ] } ,
				"fields": [ "t" , "more" ] ,
			} );
			let answer = host.query_as( key , collection , &query ).unwrap();
			assert_eq!( ids( &answer ) , [ "b" , "c" ] );
			assert_eq!( answer[ "items" ][ 0 ][ "data" ] , json!( { "t": "Milk" } ) );
			assert_eq!( answer[ "items" ][ 0 ][ "revision" ] , 1 );
			assert_eq!( answer[ "count" ] , 3 );
			assert_eq!( answer[ "totals" ][ 0 ][ "values" ][ 0 ][ "sum" ] , 6 );
			let mut query = query;
			query[ "cursor" ] = answer[ "next" ].clone();
			let answer = host.query_as( key , collection , &query ).unwrap();
			assert_eq!( ( ids( &answer ) , &answer[ "next" ] ) , ( vec![ "a" ] , &json!( "" ) ) );
		}
		let search =
			json!( { "search": { "text": "milk" , "fields": [ "t" ] } , "count": true } );
		let answer = host.query( collection , &search ).unwrap();
		assert_eq!( ( ids( &answer ).len() , &answer[ "count" ] ) , ( 2 , &json!( 2 ) ) );
		assert!( answer.get( "totals" ).is_none() );
		assert_eq!( ids( &host.query_as( "page two" , collection , &search ).unwrap() ) , [ "theirs" ] );
	}
	// Only one of them says which fields to search.
	let search = json!( { "search": { "text": "oat" } } );
	assert_eq!( ids( &host.query( INDEXED , &search ).unwrap() ) , [ "a" ] );
	assert_eq!( host.query( PLAIN , &search ).unwrap_err().details[ "field" ] , "search".into() );
	assert_eq!( code( host.query( "not-made" , &json!( {} ) ) ) , "not_found" );
	assert_eq!( code( host.query( "other" , &json!( {} ) ) ) , "not_listed" );
}

#[ test ]
fn a_page_is_no_larger_than_a_call() {
	let host = Host::new();
	let long = "x".repeat( 900 );
	for collection in [ PLAIN , INDEXED ] {
		host.fill(
			collection ,
			( 0..12 ).map( |at| ( at.to_string() , json!( { "n": at , "long": long } ) ) ) ,
		);
		let mut seen = Vec::new();
		let mut query = json!( { "sort": [ { "field": "n" } ] , "cursor": "" } );
		loop {
			let answer = host.query( collection , &query ).unwrap();
			assert!( answer.to_string().len() < 5200 );
			seen.extend( ids( &answer ).into_iter().map( str::to_owned ) );
			query[ "cursor" ] = answer[ "next" ].clone();
			if answer[ "next" ] == "" {
				break;
			}
		}
		assert_eq!( seen , ( 0..12 ).map( |at| at.to_string() ).collect::<Vec<_>>() );
	}
}

/// Every write changes the index on the disk and in memory.
#[ test ]
fn an_index_is_never_behind() {
	let mut host = Host::new();
	let queries = [
		json!( { "where": { "field": "n" , "op": "at_least" , "value": 3 } , "sort": [ { "field": "/o/x" , "descending": true } , { "field": "n" } ] } ) ,
		json!( { "search": { "text": "mil" , "fields": [ "t" ] } , "sort": [ { "field": "n" } ] , "count": true } ) ,
		json!( { "totals": { "group_by": [ { "field": "/o/x" } ] , "values": [ { "field": "n" , "give": [ "sum" ] } ] } , "limit": 1 , "sort": [ { "field": "n" } ] } ) ,
	];
	let check = |host: &Host| {
		for query in &queries {
			let [ mut plain , mut indexed ] =
				[ PLAIN , INDEXED ].map( |name| host.query( name , query ).unwrap() );
			assert_eq!( ids( &plain ) , ids( &indexed ) );
			for answer in [ &mut plain , &mut indexed ] {
				answer
					.as_object_mut()
					.unwrap()
					.retain( |name , _| name == "count" || name == "totals" );
			}
			assert_eq!( plain , indexed );
		}
	};
	let changes = |round: usize| {
		let id = |at: usize| ( at % 7 ).to_string();
		vec![
			(
				"docs.create" ,
				json!( { "id": format!( "new-{round}" ) , "data": { "n": 100 + round , "t": "milk" } } ) ,
			) ,
			(
				"docs.set" ,
				json!( { "id": id( round ) , "fields": { "n": round , "/o/x": round % 3 } , "create": true } ) ,
			) ,
			(
				"docs.replace" ,
				json!( { "id": id( round + 3 ) , "data": { "n": 50 + round , "t": if round.is_multiple_of( 2 ) { "Milk" } else { "oats" } } , "create": true } ) ,
			) ,
			( "docs.add_to_number" , json!( { "id": id( round ) , "field": "n" , "by": 0.5 } ) ) ,
			( "docs.remove" , json!( { "id": id( round + 3 ) , "fields": [ "t" ] } ) ) ,
			( "docs.delete" , json!( { "id": format!( "new-{}" , round / 2 ) } ) ) ,
		]
	};
	for round in 0..14 {
		for ( verb , input ) in changes( round ) {
			for collection in [ PLAIN , INDEXED ] {
				let mut input = input.clone();
				input[ "collection" ] = collection.into();
				if let Err( failure ) = host.send( verb , &input ) {
					// It is gone already.
					assert_eq!( ( verb , &*failure.code ) , ( "docs.delete" , "not_found" ) );
				}
			}
		}
		check( &host );
		if round == 9 {
			host = host.reopen();
			check( &host );
		}
	}

	// A batch that fails changes nothing.
	let set = json!( { "verb": "docs.set" , "input": { "collection": INDEXED , "id": "1" , "fields": { "n": 9999 } } } );
	let fails = json!( { "verb": "docs.set" , "input": { "collection": INDEXED , "id": "none" , "fields": {} } } );
	assert!( host.send( "docs.batch" , &json!( { "changes": [ set , fails ] } ) ).is_err() );
	check( &host );

	// A record that is missing or was made for other fields is made again.
	let place = host.instance.collections.find( INDEXED ).unwrap().id;
	let records =
		|host: &Host| host.instance.database.view( |tx| tx.all::<Value>( DOC_INDEX ) ).unwrap();
	let before = records( &host );
	assert!( before.len() > 10 && before.iter().all( |( at , _ )| at.starts_with( place.as_bytes() ) ) );
	let host = host.reopen();
	host.instance
		.database
		.update( |tx| {
			for ( at , ( key , record ) ) in before.iter().enumerate() {
				let mut record = record.clone();
				record[ "fields" ][ 0 ] = "/other".into();
				match at % 3 {
					0 => tx.delete( DOC_INDEX , key )? ,
					1 => tx.put( DOC_INDEX , key , &record )? ,
					_ => {}
				}
			}
			Ok( () )
		} )
		.unwrap();
	check( &host );
	assert_eq!( records( &host ) , before );
}

#[ test ]
fn an_index_with_writers_and_readers_at_once() {
	let host = Host::new();
	host.fill( INDEXED , ( 0..20 ).map( |at| ( at.to_string() , json!( { "n": 1 } ) ) ) );
	thread::scope( |scope| {
		for writer in 0..3 {
			let host = &host;
			scope.spawn( move || {
				for at in 0..15 {
					// Both change or none does, so the sum stays the same.
					let add = |id: usize , by: i64| {
						let input = json!( { "collection": INDEXED , "id": id.to_string() , "field": "n" , "by": by } );
						json!( { "verb": "docs.add_to_number" , "input": input } )
					};
					let changes = [ add( ( at + writer ) % 20 , 5 ) , add( ( at * 3 + writer + 1 ) % 20 , -5 ) ];
					host.send( "docs.batch" , &json!( { "changes": changes } ) ).unwrap();
				}
			} );
		}
		for _ in 0..3 {
			scope.spawn( || {
				for _ in 0..60 {
					let totals = json!( { "totals": { "values": [ { "field": "n" , "give": [ "sum" ] } ] } , "limit": 1 } );
					let answer = host.query( INDEXED , &totals ).unwrap();
					assert_eq!( answer[ "totals" ][ 0 ][ "values" ][ 0 ][ "sum" ] , 20 );
				}
			} );
		}
	} );
}

#[ test ]
fn more_docs_than_one_query_can_open() {
	let host = Host::new();
	for collection in [ PLAIN , INDEXED ] {
		host.fill(
			collection ,
			( 0..10_001 ).map( |at| ( at.to_string() , json!( { "n": at , "m": at } ) ) ) ,
		);
	}
	let over = |field: &str| json!( { "where": { "field": field , "op": "over" , "value": 9998 } , "sort": [ { "field": field } ] } );
	assert_eq!( ids( &host.query( INDEXED , &over( "n" ) ).unwrap() ) , [ "9999" , "10000" ] );
	let refused = |collection: &str , query: &Value| {
		let failure = host.query( collection , query ).unwrap_err();
		assert_eq!( ( failure.status , &*failure.code ) , ( 400 , "needs_index" ) );
		failure.details[ "field" ].clone()
	};
	assert_eq!( refused( INDEXED , &over( "m" ) ) , "/m".into() );
	assert_eq!( refused( PLAIN , &over( "n" ) ) , "/n".into() );
	assert_eq!(
		refused( INDEXED , &json!( { "totals": { "group_by": [ { "field": "m" } ] } } ) ) ,
		"/m".into()
	);
	assert_eq!(
		refused( INDEXED , &json!( { "search": { "text": "a" , "fields": [ "n" , "m" ] } } ) ) ,
		"/m".into()
	);
	// Without a field, no doc has to be opened to find them.
	assert_eq!(
		host.query( PLAIN , &json!( { "count": true , "limit": 1 } ) ).unwrap()[ "count" ] ,
		10_001
	);
	// With one fewer it works, and docs of others do not count.
	host.send( "docs.delete" , &json!( { "collection": PLAIN , "id": "0" } ) ).unwrap();
	host.send_as(
		"page two" ,
		"docs.create" ,
		&json!( { "collection": PLAIN , "data": { "n": 9999 } } ) ,
	)
	.unwrap();
	assert_eq!( ids( &host.query( PLAIN , &over( "n" ) ).unwrap() ) , [ "9999" , "10000" ] );
}
