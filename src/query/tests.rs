use jiff::tz::TimeZone;

use super::dates::Span;
use super::text::fold;
use super::*;
use crate::indexes::{ Fields , Indexed };

fn object( json: Json ) -> Object {
	match json {
		Json::Object( object ) => object ,
		other => panic!( "{other} is not an object" ) ,
	}
}

fn list( json: Json ) -> Vec<Json> {
	match json {
		Json::List( list ) => list ,
		other => panic!( "{other} is not a list" ) ,
	}
}

fn text( json: &Json ) -> &str {
	match json {
		Json::Text( text ) => text ,
		other => panic!( "{other} is not a text" ) ,
	}
}

fn read( json: &str ) -> Object {
	object( Json::parse( json.as_bytes() ).unwrap() )
}

/// Takes one list out of a file or a case.
fn take( from: &mut Object , name: &str ) -> Vec<Json> {
	from.remove( name ).map( list ).unwrap_or_default()
}

fn uuid( number: usize ) -> Uuid {
	format!( "00000000-0000-4000-8000-{number:012x}" ).parse().unwrap()
}

/// Runs a query over docs that are opened and over index records, which have to give the
/// same.
fn run( input: Object , usual: &[ Path ] , docs: &[ ( Uuid , Object ) ] ) -> Result<( Query , Found ) , Failure> {
	let query = Query::read( &Input::from( input ) , usual )?;
	let mut open = query.start();
	for ( doc , data ) in docs {
		open.take( *doc , data )?;
	}
	let open = open.finish();
	let mut fields = Fields::default();
	for field in query.fields() {
		if !fields.has( field ) {
			let words =
				query.search.as_ref().is_some_and( |search| search.fields.contains( field ) );
			if words { &mut fields.text } else { &mut fields.filter }.push( field.clone() );
		}
	}
	let mut indexed = query.start();
	for ( doc , data ) in docs {
		let entry = fields.record( data ).open( () ).unwrap();
		indexed.take( *doc , &Indexed { fields: &fields , entry: &entry } )?;
	}
	let indexed = indexed.finish();
	let shown = |found: &Found| {
		let places: Vec<_> = found.places.iter().map( |place| query.cursor( place ) ).collect();
		( places , found.more , found.extras.clone() )
	};
	assert_eq!( shown( &open ) , shown( &indexed ) );
	Ok( ( query , open ) )
}

#[ test ]
fn cases_that_the_shell_has_too() {
	let mut file = read( include_str!( "../../tests/alike/query.json" ) );
	let doc = |doc| {
		let mut doc = object( doc );
		( text( &doc[ "uuid" ] ).parse().unwrap() , object( doc.remove( "data" ).unwrap() ) )
	};
	let docs: Vec<_> = take( &mut file , "docs" ).into_iter().map( doc ).collect();
	let cases = take( &mut file , "cases" );
	assert!( cases.len() > 120 );
	for case in cases {
		let mut case = object( case );
		let about = text( &case[ "about" ] ).to_owned();
		let input = object( case.remove( "input" ).unwrap() );
		let usual = take( &mut case , "usual" );
		let usual: Vec<_> = usual.iter().map( |path| Path::parse( text( path ) ).unwrap() ).collect();
		let got = run( input , &usual , &docs );
		if let Some( field ) = case.get( "error" ) {
			let failure = got.err().unwrap_or_else( || panic!( "{about}: no error" ) );
			let got = ( failure.status , &*failure.code , &failure.details[ "field" ] );
			assert_eq!( got , ( 400 , "bad_input" , field ) , "{about}" );
			continue;
		}
		let ( _ , found ) = got.unwrap_or_else( |failure| panic!( "{about}: {failure:?}" ) );
		let names: String =
			found.places.iter().map( |place| place.doc.to_string().pop().unwrap() ).collect();
		assert_eq!( names , text( &case[ "want" ] ) , "{about}" );
		let more = case.remove( "more" ).unwrap_or( false.into() );
		assert_eq!( Json::from( found.more ) , more , "{about}" );
		let count: Vec<_> =
			case.remove( "count" ).map( |count| ( "count" , count ) ).into_iter().collect();
		assert_eq!( found.extras , count , "{about}" );
	}
}

/// Whoever may ask must not be able to fill the memory with one question.
#[ test ]
fn long_values_take_little_memory() {
	let long = |number: usize| Json::from( format!( "{number}{}" , "a".repeat( 1_000_000 ) ) );
	// Together they are more than there is for all answers.
	let docs = 150;
	assert!( docs * 2_000_000 > Share::Answers.most() );
	let sorted = r#"{"sort":[{"field":"t"}],"limit":3}"#;
	let query = Query::read( &Input::from( read( sorted ) ) , &[] ).unwrap();
	let mut run = query.start();
	for number in ( 100..100 + docs ).rev() {
		run.take( uuid( number ) , &Object::from( [ ( "t".to_owned() , long( number ) ) ] ) ).unwrap();
	}
	let names: Vec<_> = run.finish().places.iter().map( |place| place.doc ).collect();
	assert_eq!( names , [ uuid( 100 ) , uuid( 101 ) , uuid( 102 ) ] );

	// What a doc without the field counts as is there only once.
	let mut one = object( Json::parse( br#"{"field":"none"}"# ).unwrap() );
	one.insert( "if_missing".to_owned() , Json::from( "a".repeat( 40_000 ) ) );
	let sorts = Json::List( vec![ Json::Object( one ) ] );
	let input = Input::from( Object::from( [ ( "sort".to_owned() , sorts ) ] ) );
	let query = Query::read( &input , &[] ).unwrap();
	let mut run = query.start();
	for number in 0..2 {
		run.take( uuid( number ) , &Object::new() ).unwrap();
	}
	let missing = |place: &Place| place.values[ 0 ].clone().unwrap();
	assert!( Arc::ptr_eq( &missing( &run.found[ 0 ] ) , &missing( &run.found[ 1 ] ) ) );

	// Groups are all needed until the end.
	let query = Query::read( &Input::from( read( r#"{"totals":{"group_by":[{"field":"t"}]}}"# ) ) , &[] );
	let query = query.unwrap();
	let mut run = query.start();
	let failed = ( 0..docs ).find_map( |number| {
		let data = Object::from( [ ( "t".to_owned() , long( number ) ) ] );
		run.take( uuid( number ) , &data ).err()
	} );
	assert_eq!( failed.unwrap().code , "too_many_requests" );
}

/// One letter can become 18, and many fields can name the same text.
#[ test ]
fn room_is_there_before_it_is_used() {
	for text in [ "\u{fdfa}" , "a" , "é" , "ﬃ" , "İ" ] {
		let text = Json::from( text.repeat( 1000 ) );
		assert!( Ranked::new_takes( &text ) + 100 >= Ranked::new( &text ).size() , "{text}" );
	}
	let sort = [ r#"{"field":"t"}"#; 10 ].join( "," );
	let query = Query::read( &Input::from( read( &format!( r#"{{"sort":[{sort}]}}"# ) ) ) , &[] );
	let query = query.unwrap();
	assert_eq!( query.sort.len() , 1 );
	let data = Object::from( [ ( "t".to_owned() , Json::from( "\u{fdfa}".repeat( 333_000 ) ) ) ] );
	query.start().take( uuid( 1 ) , &data ).unwrap();

	let name = "n".repeat( 40_000 );
	let totals = format!(
		r#"{{"totals":{{"group_by":[{{"field":"g"}}],"values":[{{"field":"{name}","give":[]}}]}}}}"#
	);
	let query = Query::read( &Input::from( read( &totals ) ) , &[] ).unwrap();
	let mut run = query.start();
	for group in 0..100 {
		let data = Object::from( [ ( "g".to_owned() , ( group as u64 ).into() ) ] );
		run.take( uuid( group ) , &data ).unwrap();
	}
	let mut others = Held::of( Share::Answers );
	assert!( !others.grow( Share::Answers.most() - 100 * name.len() + 1 ) );
}

#[ test ]
fn a_query_ends_in_time() {
	let query = r#"{"where":{"or":[{"field":"t","op":"contains","value":"b"},{"field":"t","op":"is","value":"c"}]}}"#;
	let query = Query::read( &Input::from( read( query ) ) , &[] ).unwrap();
	let mut run = query.start();
	run.take( uuid( 1 ) , &Object::new() ).unwrap();
	run.ends = Instant::now();
	assert_eq!( run.take( uuid( 2 ) , &Object::new() ).unwrap_err().code , "timed_out" );
	let condition = query.condition.as_ref().unwrap();
	assert_eq!( condition.takes( &Object::new() , run.ends ).unwrap_err().code , "timed_out" );
}

#[ test ]
fn folding_that_the_shell_has_too() {
	let mut file = read( include_str!( "../../tests/alike/folding.json" ) );
	for pair in take( &mut file , "folded" ) {
		let pair = list( pair );
		assert_eq!( fold( text( &pair[ 0 ] ) ) , text( &pair[ 1 ] ) , "{}" , pair[ 0 ] );
	}
	for pair in take( &mut file , "words" ) {
		let pair = list( pair );
		let got = words( text( &pair[ 0 ] ) ).iter().map( |word| word.as_str().into() ).collect();
		assert_eq!( Json::List( got ) , pair[ 1 ] , "{}" , pair[ 0 ] );
	}
}

#[ test ]
fn totals_that_the_shell_has_too() {
	let mut file = read( include_str!( "../../tests/alike/totals.json" ) );
	for case in take( &mut file , "spans" ) {
		let case = list( case );
		let zone = TimeZone::get( text( &case[ 2 ] ) ).unwrap();
		let got = Span::read( text( &case[ 1 ] ) ).unwrap().of( text( &case[ 0 ] ) , &zone );
		assert_eq!( Json::from( got ) , case[ 3 ] , "{case:?}" );
	}
	for case in take( &mut file , "totals" ) {
		let mut case = object( case );
		let docs = take( &mut case , "docs" ).into_iter().enumerate();
		let docs: Vec<_> = docs.map( |( at , data )| ( uuid( at ) , object( data ) ) ).collect();
		let input = Object::from( [ ( "totals".to_owned() , case.remove( "totals" ).unwrap() ) ] );
		let ( _ , found ) = run( input , &[] , &docs ).unwrap();
		assert_eq!( found.extras[ 0 ].1 , case[ "want" ] , "{}" , case[ "about" ] );
	}
}

#[ test ]
fn too_many_groups() {
	let docs: Vec<_> = ( 0..1001 ).map( |at| ( uuid( at ) , read( &format!( "{{\"a\":{at}}}" ) ) ) ).collect();
	let input = || read( r#"{"totals":{"group_by":[{"field":"a"}]}}"# );
	let ( _ , found ) = run( input() , &[] , &docs[ 1.. ] ).unwrap();
	assert_eq!( list( found.extras[ 0 ].1.clone() ).len() , 1000 );
	let failure = run( input() , &[] , &docs ).err().unwrap();
	assert_eq!( ( failure.status , &*failure.code ) , ( 413 , "too_big" ) );
}

/// Changes a doc on each page too, one that was shown and one that was not.
#[ test ]
fn page_by_page() {
	let data = |at: usize| {
		read( &match at % 7 {
			0 => "{}".to_owned() ,
			1 => r#"{"a":[1]}"#.to_owned() ,
			2 => r#"{"a":"\u00c9clair"}"#.to_owned() ,
			_ => format!( r#"{{"a":{},"b":{}}}"# , at * 7919 % 50 , at % 3 ) ,
		} )
	};
	for sort in [
		"[]" ,
		r#"[{"field":"a"},{"field":"b","descending":true}]"# ,
		r#"[{"field":"b","descending":true}]"# ,
	] {
		let mut docs: Vec<_> = ( 0..1200 ).map( |at| ( uuid( at ) , data( at ) ) ).collect();
		let mut seen = Vec::new();
		let mut moved = Vec::new();
		let mut cursor = String::new();
		loop {
			let input = read( &format!( r#"{{"sort":{sort},"limit":97,"cursor":"{cursor}"}}"# ) );
			let ( query , found ) = run( input , &[] , &docs ).unwrap();
			seen.extend( found.places.iter().map( |place| place.doc ) );
			if !found.more {
				break;
			}
			assert_eq!( found.places.len() , 97 );
			cursor = query.cursor( found.places.last().unwrap() );
			for at in [ seen.len() / 2 , 1199 - seen.len() ] {
				docs[ at ].1 = read( r#"{"a":25,"b":1}"# );
				moved.push( docs[ at ].0 );
			}
		}
		seen.retain( |doc| !moved.contains( doc ) );
		moved.sort_unstable();
		moved.dedup();
		assert_eq!( seen.len() , docs.len() - moved.len() , "{sort}" );
		seen.sort_unstable();
		seen.dedup();
		assert_eq!( seen.len() , docs.len() - moved.len() , "{sort}" );

		// A cursor belongs to one query, but its page can have another size.
		let input = |sort: &str| {
			let text =
				format!( r#"{{"sort":{sort},"limit":5,"count":true,"cursor":"{cursor}"}}"# );
			run( read( &text ) , &[] , &docs )
		};
		assert!( input( sort ).is_ok() );
		let failure = input( r#"[{"field":"c"}]"# ).err().unwrap();
		assert_eq!( failure.details[ "field" ] , "cursor".into() );
	}
}
