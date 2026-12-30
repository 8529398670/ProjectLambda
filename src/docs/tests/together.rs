//! What several people did with shared docs: how it is taken back, and who hears of it.

use super::lists::{ Crew , Draft , G , L , manager , member , name_of };
use super::sealed::A;
use super::*;

const PEOPLE: [ Uuid; 3 ] = [ ONE , OTHER , THREE ];
const IDS: [ &str; 4 ] = [ "a" , "b" , "c" , "d" ];

/// The same made-up numbers in every run.
struct Dice( u64 );

impl Dice {
	fn roll( &mut self , sides: usize ) -> usize {
		self.0 ^= self.0 << 13;
		self.0 ^= self.0 >> 7;
		self.0 ^= self.0 << 17;
		usize::try_from( self.0 % sides as u64 ).unwrap()
	}
}

/// Three people with room for many docs, and a list with all of them.
fn crew() -> ( Crew , Draft ) {
	let crew = Crew::new();
	for who in [ OTHER , THREE ] {
		crew.host().people.limit_test_storage( who , 10_000_000 );
	}
	let members = json!( [ manager( ONE ) , member( OTHER , "change" ) , member( THREE , "change" ) ] );
	let list = Draft::first( L , "list" , members );
	crew.save( ONE , &list , &PEOPLE.map( |who| ( who , 2 ) ) ).unwrap();
	( crew , list )
}

impl Crew {
	fn ask( &self , by: Uuid , verb: &str , input: &Value ) -> Result<Value , Failure> {
		self.host().send_as( name_of( by ) , verb , input )
	}

	fn on_board( &self , by: Uuid , verb: &str , id: &str , more: &Value ) -> Result<Value , Failure> {
		let mut input = json!( { "collection": "boards" , "id": id } );
		input.as_object_mut().unwrap().extend( more.as_object().unwrap().clone() );
		self.ask( by , verb , &input )
	}

	/// What is in the boards, now or after an action.
	fn boards( &self , by: Uuid , at: Option<&str> ) -> Value {
		let mut input = json!( { "collection": "boards" , "ids": IDS } );
		if let Some( at ) = at {
			input[ "at" ] = at.into();
		}
		self.ask( by , "docs.get" , &input ).unwrap()[ "items" ].take()
	}

	/// The newest action that somebody sees.
	fn newest( &self , by: Uuid ) -> Value {
		self.ask( by , "actions.list" , &json!( { "limit": 1 } ) ).unwrap()[ "items" ][ 0 ].take()
	}

	fn labels( &self , by: Uuid , input: &Value ) -> Vec<String> {
		let items = self.ask( by , "actions.list" , input ).unwrap()[ "items" ].take();
		let name = |one: &Value| {
			let name = one[ "docs" ][ 0 ][ "name" ].as_str().unwrap_or( "-" );
			format!( "{}:{name}" , one[ "account" ].as_str().unwrap().split( '-' ).next().unwrap() )
		};
		items.as_array().unwrap().iter().map( name ).collect()
	}
}

/// Gives what a doc has without what counts up.
fn data_of( items: &Value ) -> Vec<Value> {
	let mut all: Vec<_> = items.as_array().unwrap().to_vec();
	all.sort_by_key( |one| one[ "id" ].as_str().unwrap().to_owned() );
	all.into_iter().map( |one| json!( [ one[ "id" ] , one[ "data" ] ] ) ).collect()
}

#[ test ]
fn everybody_sees_how_it_was_after_each_change() {
	let ( crew , _ ) = crew();
	let ( mut dice , mut states ) = ( Dice( 11 ) , Vec::new() );
	while states.len() < 250 {
		let ( who , id ) = ( PEOPLE[ dice.roll( 3 ) ] , IDS[ dice.roll( 4 ) ] );
		let ( n , item ) = ( dice.roll( 9 ) , dice.roll( 4 ) );
		let own = format!( "/of/{}" , dice.roll( 3 ) );
		let done = match dice.roll( 11 ) {
			0..=2 => {
				let more = json!( { "data": { "n": n } , "list": L.to_string() } );
				crew.on_board( who , "docs.create" , id , &more )
			}
			3 | 4 => crew.on_board(
				who ,
				"docs.set" ,
				id ,
				&json!( { "fields": { "n": n , own: item } } ) ,
			) ,
			5 => crew.on_board(
				who ,
				"docs.add_to_list" ,
				id ,
				&json!( { "field": "l" , "items": [ n , item ] } ) ,
			) ,
			6 => crew.on_board( who , "docs.delete" , id , &json!( {} ) ) ,
			7 => crew.on_board( who , "docs.restore" , id , &json!( {} ) ) ,
			8 => crew.ask( who , "actions.redo" , &json!( { "skip_clashes": true } ) ) ,
			_ => crew.ask( who , "actions.undo" , &json!( { "skip_clashes": true } ) ) ,
		};
		if done.is_ok() {
			let newest = crew.newest( who );
			let action = newest[ "action" ].as_str().unwrap().to_owned();
			// One that made nothing different is not listed.
			if states.last().is_none_or( |( last , _ )| *last != action ) {
				states.push( ( action , crew.boards( ONE , None ) ) );
			}
		}
	}
	for ( number , ( action , was ) ) in states.iter().enumerate() {
		let who = PEOPLE[ number % 3 ];
		assert_eq!( crew.boards( who , Some( action ) ) , *was , "after change {number}" );
	}
	// All of it goes back to a point, whoever did it, and that goes back itself.
	let ( action , was ) = &states[ 30 ];
	let before = crew.boards( ONE , None );
	let back = json!( { "action": action , "everyone": true } );
	crew.ask( OTHER , "actions.go_back" , &back ).unwrap();
	assert_eq!( data_of( &crew.boards( ONE , None ) ) , data_of( was ) );
	assert_eq!( crew.ask( OTHER , "actions.look_back" , &back ).unwrap()[ "count" ] , 0 );
	crew.ask( OTHER , "actions.undo" , &json!( {} ) ).unwrap();
	assert_eq!( data_of( &crew.boards( ONE , None ) ) , data_of( &before ) );
}

#[ test ]
fn each_takes_back_only_their_own() {
	let ( crew , _ ) = crew();
	let mut dice = Dice( 5 );
	for id in IDS {
		let more = json!( { "data": {} , "list": L.to_string() } );
		crew.on_board( ONE , "docs.create" , id , &more ).unwrap();
	}
	let mut wanted = IDS.map( |id| ( id , serde_json::Map::new() ) );
	let mut counts = [ 0; 3 ];
	for _ in 0..90 {
		let ( who , at , n ) = ( dice.roll( 3 ) , dice.roll( 4 ) , dice.roll( 1000 ) );
		let field = format!( "p{who}-{}" , dice.roll( 3 ) );
		if wanted[ at ].1.get( &field ) == Some( &json!( n ) ) {
			continue;
		}
		crew.on_board(
			PEOPLE[ who ] ,
			"docs.set" ,
			IDS[ at ] ,
			&json!( { "fields": { format!( "/{field}" ): n } } ) ,
		)
		.unwrap();
		wanted[ at ].1.insert( field , n.into() );
		counts[ who ] += 1;
	}
	let check = |without: &[ usize ]| {
		let now = crew.boards( THREE , None );
		let left = wanted.clone().map( |( id , mut data )| {
			data.retain( |name , _| {
				!without.iter().any( |who| name.starts_with( &format!( "p{who}-" ) ) )
			});
			json!( [ id , data ] )
		});
		assert_eq!( data_of( &now ) , left );
	};
	let press = |who: usize , verb: &str| {
		for _ in 0..counts[ who ] {
			let done = crew.ask( PEOPLE[ who ] , verb , &json!( {} ) ).unwrap();
			assert_eq!( done[ "clashes" ] , json!( [] ) );
		}
	};
	check( &[] );
	for who in 0..3 {
		press( who , "actions.undo" );
		check( &[ who ] );
		press( who , "actions.redo" );
		check( &[] );
	}
	press( 0 , "actions.undo" );
	press( 2 , "actions.undo" );
	check( &[ 0 , 2 ] );
}

#[ test ]
fn a_field_that_somebody_else_changed_is_a_clash() {
	let ( crew , _ ) = crew();
	let more = json!( { "data": { "n": 1 , "t": "x" } , "list": L.to_string() } );
	crew.on_board( ONE , "docs.create" , "a" , &more ).unwrap();
	crew.on_board( ONE , "docs.set" , "a" , &json!( { "fields": { "n": 2 , "t": "y" } } ) ).unwrap();
	crew.on_board( OTHER , "docs.set" , "a" , &json!( { "fields": { "n": 3 } } ) ).unwrap();
	let failure = crew.ask( ONE , "actions.undo" , &json!( {} ) ).unwrap_err();
	assert_eq!( failure.details[ "clashes" ].to_string().matches( "/n" ).count() , 1 );
	crew.ask( ONE , "actions.undo" , &json!( { "skip_clashes": true } ) ).unwrap();
	assert_eq!( crew.boards( ONE , None )[ 0 ][ "data" ] , json!( { "n": 3 , "t": "x" } ) );
}

#[ test ]
fn who_cannot_change_a_doc_any_more_takes_nothing_back() {
	let ( crew , list ) = crew();
	for id in [ "a" , "b" ] {
		let more = json!( { "data": { "n": 1 , "t": id } , "list": L.to_string() } );
		crew.on_board( ONE , "docs.create" , id , &more ).unwrap();
	}
	crew.on_board( OTHER , "docs.create" , "c" , &json!( { "data": { "t": "own" } } ) ).unwrap();
	crew.on_board( OTHER , "docs.set" , "a" , &json!( { "fields": { "n": 2 } } ) ).unwrap();
	crew.on_board( OTHER , "docs.delete" , "b" , &json!( {} ) ).unwrap();
	assert_eq!( crew.labels( OTHER , &json!( {} ) ).len() , 5 );
	assert_eq!( crew.labels( OTHER , &json!( { "account": ONE.to_string() } ) ).len() , 2 );
	// Of what is not shared nobody else hears.
	assert_eq!( crew.labels( ONE , &json!( {} ) ).len() , 4 );
	let made = crew.newest( OTHER );

	let less =
		list.next( json!( [ manager( ONE ) , member( OTHER , "read" ) , member( THREE , "read" ) ] ) , false );
	crew.save( ONE , &less , &[] ).unwrap();
	assert_eq!( code( crew.ask( OTHER , "actions.undo" , &json!( {} ) ) ) , "cannot_undo" );
	assert_eq!( crew.labels( OTHER , &json!( {} ) ).len() , 5 , "they can still read it" );
	assert_eq!( crew.boards( ONE , None ).as_array().unwrap().len() , 1 );

	let off = less.next( json!( [ manager( ONE ) , member( THREE , "read" ) ] ) , false );
	crew.save( ONE , &off , &[] ).unwrap();
	assert_eq!( crew.labels( OTHER , &json!( {} ) ) , [ format!( "{}:own" , &OTHER.to_string()[ ..8 ] ) ] );
	assert_eq!( code( crew.ask( OTHER , "actions.undo" , &json!( {} ) ) ) , "cannot_undo" );
	// What came before that is theirs.
	crew.ask( OTHER , "actions.undo" , &json!( {} ) ).unwrap();
	assert_eq!( crew.boards( OTHER , None ) , json!( [] ) );
	assert_eq!( crew.boards( OTHER , made[ "action" ].as_str() )[ 0 ][ "id" ] , "c" );
	// Whoever is left still sees who did it.
	let of_a = crew.labels( THREE , &json!( { "collection": "boards" , "id": "a" } ) );
	assert_eq!( of_a , [ OTHER , ONE ].map( |who| format!( "{}:a" , &who.to_string()[ ..8 ] ) ) );
}

#[ test ]
fn what_was_there_before_a_doc_was_shared_stays_with_its_owner() {
	let ( crew , _ ) = crew();
	crew.on_board( ONE , "docs.create" , "a" , &json!( { "data": { "t": "secret" } } ) ).unwrap();
	let made = crew.newest( ONE )[ "action" ].take();
	crew.on_board( ONE , "docs.set" , "a" , &json!( { "fields": { "t": "plain" } } ) ).unwrap();
	crew.on_board( ONE , "docs.move" , "a" , &json!( { "list": L.to_string() } ) ).unwrap();
	crew.on_board( ONE , "docs.set" , "a" , &json!( { "fields": { "n": 1 } } ) ).unwrap();
	let shared = crew.newest( OTHER )[ "action" ].take();
	crew.on_board( OTHER , "docs.set" , "a" , &json!( { "fields": { "n": 2 } } ) ).unwrap();
	assert_eq!( crew.labels( OTHER , &json!( {} ) ).len() , 2 );
	assert_eq!( crew.labels( ONE , &json!( {} ) ).len() , 4 );
	assert_eq!( crew.boards( OTHER , made.as_str() ) , json!( [] ) );
	assert_eq!( crew.boards( ONE , made.as_str() )[ 0 ][ "data" ] , json!( { "t": "secret" } ) );
	assert_eq!( crew.boards( OTHER , shared.as_str() )[ 0 ][ "data" ] , json!( { "t": "plain" , "n": 1 } ) );
	// Going back does not bring it out either.
	let back = json!( { "action": made , "everyone": true } );
	crew.ask( OTHER , "actions.go_back" , &back ).unwrap();
	assert_eq!( crew.boards( ONE , None )[ 0 ][ "data" ] , json!( { "t": "plain" } ) );
}

#[ test ]
fn for_good_is_for_who_decides_about_the_doc() {
	let ( crew , _ ) = crew();
	for ( who , id ) in [ ( ONE , "a" ) , ( OTHER , "b" ) , ( ONE , "c" ) ] {
		let more = json!( { "data": {} , "list": L.to_string() } );
		crew.on_board( who , "docs.create" , id , &more ).unwrap();
		crew.on_board( THREE , "docs.delete" , id , &json!( {} ) ).unwrap();
	}
	let trash = |who| {
		let all = crew.ask( who , "docs.trash" , &json!( { "collection": "boards" } ) ).unwrap();
		let mut may: Vec<_> = all[ "items" ]
			.as_array()
			.unwrap()
			.iter()
			.map( |one| ( one[ "id" ].to_string() , one[ "deleted" ][ "can_purge" ] != json!( false ) ) )
			.collect();
		may.sort();
		may.into_iter().map( |( _ , may )| may ).collect::<Vec<_>>()
	};
	assert_eq!( trash( OTHER ) , [ false , true , false ] );
	assert_eq!( trash( ONE ) , [ true; 3 ] );
	assert_eq!( code( crew.on_board( OTHER , "docs.purge" , "a" , &json!( {} ) ) ) , "not_allowed" );
	let all = |who| {
		let input = json!( { "collection": "boards" , "all": true } );
		crew.ask( who , "docs.purge" , &input ).unwrap()[ "purged" ].take()
	};
	assert_eq!( ( all( THREE ) , all( OTHER ) , all( ONE ) ) , ( json!( 0 ) , json!( 1 ) , json!( 2 ) ) );
}

#[ test ]
fn a_share_is_a_step() {
	let ( crew , list ) = crew();
	let made = crew.on_board(
		ONE ,
		"docs.create" ,
		"a" ,
		&json!( { "data": { "t": "x" } , "list": L.to_string() } ) ,
	);
	let doc = made.unwrap()[ "uuid" ].take();
	let share = |draft: &Draft , share: Value , keys: &[ ( Uuid , u64 ) ]| {
		crew.save_with( ONE , draft , keys , &json!( { "share": share } ) ).unwrap();
	};
	let about = json!( { "collection": "boards" , "doc": doc } );
	let actions = || crew.labels( ONE , &json!( {} ) ).len();
	// Less for somebody is no step that can be taken back.
	let less = list.next( json!( [ manager( ONE ) , member( OTHER , "read" ) ] ) , false );
	share( &less , about.clone() , &[] );
	assert_eq!( actions() , 1 );
	let more =
		less.next( json!( [ manager( ONE ) , member( OTHER , "change" ) , member( THREE , "read" ) ] ) , true );
	crew.save_with(
		ONE ,
		&more ,
		&PEOPLE.map( |who| ( who , 2 ) ) ,
		&json!( { "share": about , "older": "AAAA" } ) ,
	)
	.unwrap();
	assert_eq!( actions() , 2 );
	let shown = crew.newest( OTHER )[ "shares" ][ 0 ].take();
	assert_eq!( shown[ "id" ] , "a" );
	assert_eq!(
		shown[ "gave" ] ,
		json!( [
			{ "account": OTHER.to_string() , "before": { "can": "read" , "manages": false , "until": null } } ,
			{ "account": THREE.to_string() , "before": null } ,
		])
	);

	let given = crew.ask( ONE , "actions.undo" , &json!( {} ) ).unwrap();
	assert_eq!( ( &given[ "docs" ] , &given[ "shares" ][ 0 ][ "share" ] ) , ( &json!( [] ) , &shown ) );
	let entry = json!( { "verb": "docs.undo" , "input": { "uuid": given[ "shares" ][ 0 ][ "uuid" ] , "leave": true } } );
	let undoes = json!( { "action": given[ "action" ] , "standing": given[ "standing" ] , "direction": "undo" } );
	let done = crew
		.ask( ONE , "docs.batch" , &json!( { "changes": [ entry ] , "undoes": undoes } ) )
		.unwrap();
	assert_eq!( ( &done[ "more" ] , &done[ "is_final" ] ) , ( &json!( false ) , &json!( true ) ) );
	assert_eq!( code( crew.ask( ONE , "actions.redo" , &json!( {} ) ) ) , "nothing_to_undo" );
	let next = crew.ask( ONE , "actions.next" , &json!( { "direction": "undo" } ) ).unwrap();
	assert_eq!( next[ "names" ] , json!( [ "x" ] ) );

	// Whoever does not manage it any more cannot take it back.
	let group = Draft::first( G , "group" , json!( [ manager( ONE ) , manager( OTHER ) ] ) );
	share( &group , json!( {} ) , &[ ( ONE , 2 ) , ( OTHER , 2 ) ] );
	assert_eq!( crew.newest( OTHER )[ "shares" ][ 0 ][ "group" ] , json!( G.to_string() ) );
	assert_eq!( crew.newest( THREE )[ "shares" ].as_array().map( Vec::len ).unwrap_or( 0 ) , 1 );
	let gone = group.next( json!( [ member( ONE , "change" ) , manager( OTHER ) ] ) , false );
	crew.save( OTHER , &gone , &[] ).unwrap();
	assert_eq!( code( crew.ask( ONE , "actions.undo" , &json!( {} ) ) ) , "cannot_undo" );
}

#[ test ]
fn notes_are_for_who_can_open_them() {
	let ( crew , list ) = crew();
	crew.put( ONE , "a" , A , 1 , None ).unwrap();
	let first = crew.newest( ONE )[ "action" ].take();
	crew.put( ONE , "a" , A , 2 , Some( &list ) ).unwrap();
	let second = crew.newest( OTHER )[ "action" ].take();
	crew.put( OTHER , "a" , A , 3 , Some( &list ) ).unwrap();
	let since = |who: Uuid , at: &Value| {
		let input = json!( { "collection": "cards" , "at": at } );
		let docs = crew.ask( who , "docs.since" , &input ).unwrap()[ "docs" ].take();
		let count = docs[ 0 ][ "notes" ].as_array().map_or( 0 , Vec::len );
		( docs.as_array().unwrap().len() , count , docs[ 0 ][ "is_cut" ].clone() )
	};
	assert_eq!( since( ONE , &first ) , ( 1 , 2 , json!( false ) ) );
	assert_eq!( since( OTHER , &first ) , ( 1 , 2 , json!( true ) ) );
	assert_eq!( since( OTHER , &second ) , ( 1 , 1 , json!( false ) ) );
	// With the action itself, for a browser that did not hear whether it was saved.
	let with_it = |at: Value| {
		let input = json!( { "collection": "cards" , "at": at , "with_it": true } );
		crew.ask( ONE , "docs.since" , &input )
	};
	let docs = with_it( second.clone() ).unwrap()[ "docs" ].take();
	let notes = docs[ 0 ][ "notes" ].as_array().unwrap();
	assert_eq!( notes.len() , 2 );
	assert!( notes.iter().any( |note| note[ "action" ] == second ) );
	assert_eq!( with_it( first ).unwrap()[ "docs" ][ 0 ][ "notes" ].as_array().unwrap().len() , 3 );
	assert!( with_it( json!( Uuid::random() ) ).is_err() );
	assert_eq!( crew.labels( OTHER , &json!( {} ) ).len() , 2 );
	assert_eq!( crew.labels( ONE , &json!( {} ) ).len() , 3 );
}

#[ test ]
fn after_one_that_cannot_be_undone_comes_the_next() {
	let ( crew , list ) = crew();
	let more = json!( { "data": { "t": "x" } , "list": L.to_string() } );
	crew.on_board( ONE , "docs.create" , "a" , &more ).unwrap();
	crew.on_board( OTHER , "docs.set" , "a" , &json!( { "fields": { "t": "first" } } ) ).unwrap();
	let less =
		list.next( json!( [ manager( ONE ) , member( OTHER , "read" ) , member( THREE , "read" ) ] ) , false );
	crew.save( ONE , &less , &[] ).unwrap();
	assert_eq!( code( crew.ask( OTHER , "actions.undo" , &json!( {} ) ) ) , "cannot_undo" );
	let again = less.next( list.members.clone() , false );
	crew.save( ONE , &again , &[] ).unwrap();
	// Also if the page says that it belongs to the one before, as it does while somebody types.
	let first = crew.newest( OTHER )[ "action" ].take();
	let input = json!( { "collection": "boards" , "id": "a" , "fields": { "t": "second" } } );
	let more = json!( { "part_of": first } );
	undo::send_in_as( name_of( OTHER ) , crew.host() , "docs.set" , &input , &more ).unwrap();
	assert_eq!( crew.labels( OTHER , &json!( {} ) ).len() , 3 );
	crew.ask( OTHER , "actions.undo" , &json!( {} ) ).unwrap();
	assert_eq!( crew.boards( ONE , None )[ 0 ][ "data" ] , json!( { "t": "first" } ) );
}
