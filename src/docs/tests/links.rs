//! Links for people with no account, and drop boxes.

use super::lists::{ Crew , Draft , L , M , manager , member , text_of };
use super::sealed::A;
use super::*;
use crate::encryption::{ BOX_GROWS , BoxKey , KEY_SIZE , Statement , WRAPPED_KEY_SIZE };

const VIEW: Uuid = Uuid( [ 60; 16 ] );
const SEND: Uuid = Uuid( [ 61; 16 ] );
const DROP: Uuid = Uuid( [ 62; 16 ] );

/// A crew with one doc for two, which only `ONE` manages.
fn crew() -> ( Crew , Draft ) {
	let crew = Crew::new();
	for who in [ OTHER , THREE ] {
		crew.host().people.limit_test_storage( who , 1_000_000 );
	}
	let first = Draft::first( L , "list" , json!( [ manager( ONE ) , member( OTHER , "change" ) ] ) );
	crew.save( ONE , &first , &[ ( ONE , 2 ) , ( OTHER , 2 ) ] ).unwrap();
	crew.put( ONE , "a" , A , 1 , Some( &first ) ).unwrap();
	crew.put( ONE , "own" , Uuid( [ 70; 16 ] ) , 1 , None ).unwrap();
	( crew , first )
}

fn public() -> String {
	text_of( BoxKey::random().public().as_bytes() )
}

impl Crew {
	fn cards( &self ) -> Uuid {
		self.host().instance.collections.find( "cards" ).unwrap().id
	}

	fn text_of_view( &self , more: &Value ) -> Value {
		let mut text = json!( {
			"id": VIEW.to_string() , "kind": "view" , "app": Reach::nothing( VIEW , VIEW ).app.to_string() ,
			"list": L.to_string() , "collections": [ self.cards().to_string() ] , "key": public() ,
		});
		text.as_object_mut().unwrap().extend( more.as_object().unwrap().clone() );
		text
	}

	/// Saves a link with the secrets of its list up to `to`.
	fn link( &self , by: Uuid , text: &Value , to: Option<u64> ) -> Result<Value , Failure> {
		let text = text.to_string();
		let mut input = json!( {
			"signature": text_of( &self.keys[ &by ].sign( &Statement::link_text( &text ) ) ) ,
			"text": text , "key_number": 2 , "secret": text_of( &[ 9; KEY_SIZE ] ) ,
		});
		if let Some( to ) = to {
			input[ "from" ] = 1.into();
			input[ "to" ] = to.into();
			input[ "key" ] = sealed( to ).into();
		}
		self.host().send_as( super::lists::name_of( by ) , "links.make" , &input )
	}

	fn visit( &self , verb: &str , input: &Value ) -> Result<Value , Failure> {
		self.host().send_as( &format!( "view {VIEW}" ) , verb , input )
	}

	fn works( &self , link: Uuid ) -> bool {
		self.host().people.live_link( &self.host().instance , link ).unwrap().is_some()
	}

	fn due( &self , who: &str ) -> Value {
		self.host().send_as( who , "lists.due" , &json!( {} ) ).unwrap()
	}

	fn make_box( &self , who: &str , key: usize , more: &Value ) -> Result<Value , Failure> {
		let mut input = json!( {
			"collection": "cards" , "doc": "a" , "revision": 2 , "id": DROP.to_string() , "public": public() ,
			"key": text_of( &vec![ 1; key ] ) , "lock": null ,
		});
		input.as_object_mut().unwrap().extend( more.as_object().unwrap().clone() );
		self.host().send_as( who , "boxes.make" , &input )
	}

	fn drop_in( &self , size: usize ) -> Result<Value , Failure> {
		let input = json!( { "id": Uuid::random().to_string() , "sealed": text_of( &vec![ 5; size ] ) } );
		self.host().send_as( &format!( "send {DROP}" ) , "entries.add" , &input )
	}
}

/// What a browser seals for a link: one key of each collection for each secret.
fn sealed( count: u64 ) -> String {
	text_of( &vec![ 1; BOX_GROWS + KEY_SIZE * usize::try_from( count ).unwrap() ] )
}

#[ test ]
fn who_can_make_a_view_link() {
	let ( crew , first ) = crew();
	let text = crew.text_of_view( &json!( {} ) );
	// Only who manages the list, with all of its secrets, signed as it is.
	assert_eq!( code( crew.link( OTHER , &text , Some( 1 ) ) ) , "not_allowed" );
	assert_eq!( code( crew.link( THREE , &text , Some( 1 ) ) ) , "not_allowed" );
	assert_eq!( code( crew.link( ONE , &text , None ) ) , "bad_input" );
	assert_eq!( code( crew.link( ONE , &text , Some( 2 ) ) ) , "changed" );
	for more in [
		json!( { "app": VIEW.to_string() } ) ,
		json!( { "id": THREE.to_string() } ) ,
		json!( { "ends": "2020-01-01T00:00:00Z" } ) ,
		json!( { "collections": [ VIEW.to_string() ] } ) ,
		json!( { "collections": [] } ) ,
		json!( { "box": VIEW.to_string() } ) ,
		json!( { "more": 1 } ) ,
	] {
		let answer = crew.link( ONE , &crew.text_of_view( &more ) , Some( 1 ) );
		assert_eq!( code( answer ) , "bad_input" , "{more}" );
	}
	crew.link( ONE , &text , Some( 1 ) ).unwrap();
	assert_eq!( code( crew.link( ONE , &text , Some( 1 ) ) ) , "bad_input" );
	assert!( crew.works( VIEW ) );

	// Everybody on the list sees that it is there, and nobody else.
	let list = |who: &str| crew.host().send_as( who , "links.list" , &json!( {} ) ).unwrap();
	let shown = &list( "page other" )[ "items" ][ 0 ];
	assert_eq!( ( &shown[ "by" ] , &shown[ "works" ] ) , ( &json!( ONE.to_string() ) , &json!( true ) ) );
	assert_eq!( shown[ "text" ] , text.to_string() );
	assert_eq!( list( "page three" )[ "items" ] , json!( [] ) );

	// Its maker does not manage the list any more, so the link does not show it any more.
	let second = first.next( json!( [ member( ONE , "change" ) , manager( OTHER ) ] ) , false );
	crew.save( ONE , &second , &[] ).unwrap();
	assert!( !crew.works( VIEW ) );
	assert_eq!(
		crew.visit( "docs.query" , &json!( { "collection": "cards" } ) ).unwrap()[ "items" ] ,
		json!( [] )
	);
	crew.host()
		.instance
		.database
		.update( |tx| crate::links::end_over( tx , jiff::Timestamp::now() ) )
		.unwrap();
	assert_eq!( list( "page other" )[ "items" ] , json!( [] ) );
	assert!( crew.due( "page other" ).to_string().contains( &L.to_string() ) );
}

#[ test ]
fn what_a_view_link_shows() {
	let ( crew , first ) = crew();
	crew.link( ONE , &crew.text_of_view( &json!( {} ) ) , Some( 1 ) ).unwrap();
	let on = |id: &str| json!( { "collection": "cards" , "id": id } );
	let doc = crew.visit( "docs.get" , &on( "a" ) ).unwrap();
	assert_eq!( ( &doc[ "can" ] , &doc[ "list" ][ "secret" ] ) , ( &json!( "read" ) , &json!( 1 ) ) );
	assert!( doc[ "sealed" ][ "body" ].is_string() );
	assert_eq!( code( crew.visit( "docs.get" , &on( "own" ) ) ) , "not_found" );

	// New ones come along as they do for an account.
	let changes = |after: &str| {
		crew.visit( "docs.changes" , &json!( { "collection": "cards" , "after": after } ) ).unwrap()
	};
	let all = changes( "" );
	assert_eq!( all[ "items" ].as_array().unwrap().len() , 1 , "{all}" );
	let at = all[ "next" ].as_str().unwrap();
	crew.put( OTHER , "b" , Uuid( [ 71; 16 ] ) , 1 , Some( &first ) ).unwrap();
	crew.put( OTHER , "a" , A , 2 , Some( &first ) ).unwrap();
	let new = changes( at );
	assert_eq!( new[ "items" ].as_array().unwrap().len() , 2 , "{new}" );

	// Nobody is named, whoever made or changed something.
	let query = crew.visit( "docs.query" , &json!( { "collection": "cards" } ) ).unwrap();
	let get = crew.visit( "docs.get" , &on( "a" ) ).unwrap();
	for answer in [ all , new , query , get , doc ] {
		let text = answer.to_string();
		for private in
			[ "owner" , "by\"" , "signature" , "permit" , &ONE.to_string() , &OTHER.to_string() ]
		{
			assert!( !text.contains( private ) , "{private} is in {text}" );
		}
	}

	// Everything else is refused, by its name.
	let mut refused = 0;
	for verb in crew.host().dispatcher.names() {
		let verb = verb.as_str();
		if [ "docs.get" , "docs.list" , "docs.query" , "docs.changes" ].contains( &verb )
			|| [ "files.details" , "files.list" , "files.read" ].contains( &verb )
		{
			continue;
		}
		let answer = code( crew.visit( verb , &on( "a" ) ) );
		assert!( [ "read_only" , "not_allowed" ].contains( &answer.as_str() ) , "{verb}: {answer}" );
		refused += 1;
	}
	assert!( refused > 30 , "{refused}" );
	// It cannot look back. What is there now is all that it gets.
	let mut input = on( "a" );
	input[ "at" ] = Uuid::random().to_string().into();
	assert_eq!( crew.visit( "docs.get" , &input ).unwrap()[ "revision" ] , 2 );
	input[ "id" ] = "own".into();
	assert_eq!( code( crew.visit( "docs.get" , &input ) ) , "not_found" );
}

#[ test ]
fn a_view_link_and_everyone() {
	let ( crew , first ) = crew();
	crew.link( ONE , &crew.text_of_view( &json!( {} ) ) , Some( 1 ) ).unwrap();
	let everyone = crate::lists::everyone_of( crew.host().instance.id );
	let group = Draft::first( everyone , "group" , json!( [ manager( ONE ) ] ) );
	crew.save( ONE , &group , &[ ( ONE , 2 ) ] ).unwrap();
	let all = json!( { "group": everyone.to_string() , "can": "change" } );
	let other = Draft::first( M , "list" , json!( [ manager( ONE ) , all ] ) );
	crew.save( ONE , &other , &[ ( ONE , 2 ) , ( everyone , 1 ) ] ).unwrap();

	// What is for everybody is for people with an account.
	let rights = |account: Uuid , list: Uuid| {
		let sight = |tx: &Tx| {
			let sight = crate::lists::Sight::new( tx , account );
			Ok( [ false , true ].map( |is_sealed| {
				sight.of( ONE , Some( list ) , is_sealed ).unwrap().map( |found| found.can )
			}))
		};
		crew.host().instance.database.view( sight ).unwrap()
	};
	assert_eq!( rights( THREE , M )[ 0 ] , Some( Can::Change ) );
	assert_eq!( rights( VIEW , M ) , [ None , None ] );
	assert_eq!( rights( VIEW , everyone ) , [ None , None ] );
	assert_eq!( rights( VIEW , L ) , [ Some( Can::Read ); 2 ] );

	// The list of the link can be for everybody too. It gives the link no more, and no less.
	let members = json!( [ manager( ONE ) , member( OTHER , "change" ) , all ] );
	crew.save( ONE , &first.next( members , false ) , &[ ( everyone , 1 ) ] ).unwrap();
	assert_eq!( rights( VIEW , L ) , [ Some( Can::Read ); 2 ] );
}

#[ test ]
fn a_doc_that_leaves_a_link() {
	let ( crew , first ) = crew();
	crew.link( ONE , &crew.text_of_view( &json!( {} ) ) , Some( 1 ) ).unwrap();
	let changes = |after: &Value| {
		crew.visit( "docs.changes" , &json!( { "collection": "cards" , "after": after } ) ).unwrap()
	};
	let at = changes( &json!( "" ) )[ "next" ].clone();
	let other = Draft::first( M , "list" , json!( [ manager( ONE ) ] ) );
	crew.save( ONE , &other , &[ ( ONE , 2 ) ] ).unwrap();
	crew.put( ONE , "a" , A , 2 , Some( &other ) ).unwrap();
	assert_eq!( changes( &at )[ "lost" ] , json!( [ { "uuid": A.to_string() } ] ) );
	crew.put( ONE , "a" , A , 3 , Some( &first ) ).unwrap();
	assert_eq!( changes( &at )[ "items" ].as_array().unwrap().len() , 1 );
}

#[ test ]
fn a_box_of_a_doc_with_the_same_uuid() {
	let ( crew , _ ) = crew();
	crew.make_box( "page one" , WRAPPED_KEY_SIZE , &json!( { "revision": 1 } ) ).unwrap();
	crew.drop_in( BOX_GROWS + 20 ).unwrap();
	// Browsers choose the UUIDs, so another collection can have a doc with the same one.
	for ( revision , deleted , size ) in [ ( 1 , false , 20 ) , ( 2 , true , 2 ) ] {
		let key = &crew.keys[ &ONE ];
		let change = crew.shell.signed( key , 2 , ONE , "boards" , "x" , A , revision , deleted , size );
		crew.shell.send_as( "page one" , &change ).unwrap();
	}
	let purge = json!( { "collection": "boards" , "id": "x" } );
	assert_eq!( crew.host().send( "docs.purge" , &purge ).unwrap() , json!( { "purged": 1 } ) );
	let list = crew.host().send( "entries.list" , &json!( { "box": DROP.to_string() } ) ).unwrap();
	assert_eq!( list[ "items" ].as_array().unwrap().len() , 1 );
}

#[ test ]
fn a_view_link_that_is_stopped() {
	let ( crew , first ) = crew();
	crew.link( ONE , &crew.text_of_view( &json!( {} ) ) , Some( 1 ) ).unwrap();
	let second = first.next( first.members.clone() , true );
	crew.save( ONE , &second , &[ ( ONE , 2 ) , ( OTHER , 2 ) ] ).unwrap();
	// It waits for the new secret, which only a manager can add.
	let due = crew.due( "page one" );
	assert_eq!(
		( &due[ "links" ][ 0 ][ "from" ] , &due[ "links" ][ 0 ][ "id" ] ) ,
		( &json!( 2 ) , &json!( VIEW.to_string() ) )
	);
	assert_eq!( crew.due( "page other" )[ "links" ] , json!( [] ) );
	let more = |who: &str , from: u64 , to: u64| {
		let input =
			json!( { "id": VIEW.to_string() , "from": from , "to": to , "key": sealed( 1 ) } );
		crew.host().send_as( who , "links.keys" , &input )
	};
	assert_eq!( code( more( "page other" , 2 , 2 ) ) , "not_allowed" );
	assert_eq!( code( more( "page one" , 3 , 3 ) ) , "changed" );
	more( "page one" , 2 , 2 ).unwrap();
	assert_eq!( crew.due( "page one" )[ "links" ] , json!( [] ) );

	let stop =
		|who: &str| crew.host().send_as( who , "links.stop" , &json!( { "id": VIEW.to_string() } ) );
	assert_eq!( code( stop( "page three" ) ) , "not_found" );
	assert_eq!( code( stop( "page other" ) ) , "not_allowed" );
	assert!( crew.works( VIEW ) );
	assert_eq!( stop( "page one" ).unwrap()[ "list" ] , L.to_string() );
	assert!( !crew.works( VIEW ) );
	let input = json!( { "collection": "cards" , "id": "a" } );
	assert_eq!( code( crew.visit( "docs.get" , &input ) ) , "not_found" );
	assert!(
		crew.due( "page one" )[ "items" ].to_string().contains( &L.to_string() ) ,
		"{}" ,
		crew.due( "page one" )
	);
}

#[ test ]
fn a_drop_box() {
	let ( crew , first ) = crew();
	// Somebody else changed the doc last. The secret of the list is what counts.
	crew.put( OTHER , "a" , A , 2 , Some( &first ) ).unwrap();
	let one = &json!( {} );
	assert_eq!( code( crew.make_box( "page three" , WRAPPED_KEY_SIZE , one ) ) , "not_found" );
	assert_eq!( code( crew.make_box( "page other" , WRAPPED_KEY_SIZE , one ) ) , "not_allowed" );
	assert_eq!( code( crew.make_box( "page one" , KEY_SIZE , one ) ) , "bad_input" );
	crew.make_box( "page one" , WRAPPED_KEY_SIZE , &json!( { "most": 3 } ) ).unwrap();
	let send = json!( {
		"id": SEND.to_string() , "kind": "send" , "app": Reach::nothing( VIEW , VIEW ).app.to_string() , "box": DROP.to_string() ,
	});
	assert_eq!( code( crew.link( OTHER , &send , None ) ) , "not_found" );
	crew.link( ONE , &send , None ).unwrap();
	assert!( crew.works( SEND ) );

	assert_eq!( code( crew.drop_in( BOX_GROWS + 64 * 1024 + 1 ) ) , "too_big" );
	assert_eq!( code( crew.drop_in( BOX_GROWS ) ) , "bad_input" );
	crew.drop_in( BOX_GROWS + 20 ).unwrap();
	// Whoever puts something in sees nothing of the doc, the box or the storage.
	let into = |verb: &str| {
		let input = json!( { "collection": "cards" , "id": "a" , "doc": "a" , "box": DROP.to_string() } );
		code( crew.host().send_as( &format!( "send {DROP}" ) , verb , &input ) )
	};
	for verb in [ "docs.get" , "docs.list" , "boxes.list" , "entries.list" , "files.list" ] {
		assert_eq!( into( verb ) , "not_allowed" , "{verb}" );
	}
	assert_eq!( into( "entries.delete" ) , "not_allowed" );

	let list = |who: &str| {
		crew.host().send_as( who , "entries.list" , &json!( { "box": DROP.to_string() } ) )
	};
	assert_eq!( code( list( "page three" ) ) , "not_found" );
	let there = list( "page other" ).unwrap();
	assert_eq!(
		( there[ "items" ].as_array().unwrap().len() , &there[ "items" ][ 0 ][ "by" ] ) ,
		( 1 , &Value::Null )
	);

	// Many at once: what does not fit any more is refused, and the box is never fuller than it can be.
	let taken = std::thread::scope( |scope| {
		let all: Vec<_> = ( 0..20 ).map( |_| scope.spawn( || crew.drop_in( BOX_GROWS + 20 ) ) ).collect();
		all.into_iter().map( |one| one.join().unwrap() ).filter( Result::is_ok ).count()
	});
	assert_eq!( taken , 2 );
	assert_eq!( code( crew.drop_in( BOX_GROWS + 20 ) ) , "not_allowed" );

	let remove = |who: &str| {
		let ids = json!( [ there[ "items" ][ 0 ][ "id" ] ] );
		crew.host().send_as(
			who ,
			"entries.delete" ,
			&json!( { "box": DROP.to_string() , "ids": ids } ) ,
		)
	};
	let reads = first.next( json!( [ manager( ONE ) , member( OTHER , "read" ) ] ) , false );
	crew.save( ONE , &reads , &[] ).unwrap();
	assert_eq!( code( remove( "page other" ) ) , "read_only" );
	remove( "page one" ).unwrap();
	assert_eq!( list( "page one" ).unwrap()[ "items" ].as_array().unwrap().len() , 2 );

	// Closing ends its links. What came in stays.
	let close = |who: &str| {
		crew.host().send_as( who , "boxes.close" , &json!( { "box": DROP.to_string() } ) )
	};
	assert_eq!( code( close( "page other" ) ) , "not_allowed" );
	close( "page one" ).unwrap();
	assert!( !crew.works( SEND ) );
	assert_eq!( code( crew.drop_in( BOX_GROWS + 20 ) ) , "not_found" );
	assert_eq!( list( "page one" ).unwrap()[ "items" ].as_array().unwrap().len() , 2 );
	let input = json!( { "collection": "cards" , "doc": "a" } );
	let boxes = crew.host().send( "boxes.list" , &input ).unwrap();
	assert_eq!(
		( &boxes[ "items" ][ 0 ][ "is_open" ] , &boxes[ "items" ][ 0 ][ "count" ] ) ,
		( &json!( false ) , &json!( 2 ) )
	);
}

#[ test ]
fn new_keys_of_somebody_on_a_list() {
	let ( crew , first ) = crew();
	let renew = |account: Uuid| {
		let now = jiff::Timestamp::now();
		let database = &crew.host().instance.database;
		database.update( |tx| crate::lists::mark_renewed( tx , account , now ) ).unwrap();
	};
	assert!( !crew.due( "page one" ).to_string().contains( &L.to_string() ) );
	// They are not on it.
	renew( THREE );
	assert!( !crew.due( "page one" ).to_string().contains( &L.to_string() ) );
	renew( OTHER );
	assert!( crew.due( "page one" )[ "items" ][ 0 ][ "due" ].is_string() );
	// Another version without a new secret changes nothing about that.
	let second = first.next( json!( [ manager( ONE ) , member( OTHER , "read" ) ] ) , false );
	crew.save( ONE , &second , &[] ).unwrap();
	assert!( crew.due( "page one" )[ "items" ][ 0 ][ "due" ].is_string() );
	let third = second.next( json!( [ manager( ONE ) , member( OTHER , "read" ) ] ) , true );
	crew.save_all( ONE , &third , &[ ( ONE , 2 ) , ( OTHER , 2 ) ] );
	assert_eq!( crew.due( "page one" )[ "items" ] , json!( [] ) );
}

/// What a box says of its entries has to stay true, also for one that does not know it yet.
#[ test ]
fn how_many_are_in_a_box() {
	use crate::store::{ BOX_ENTRIES , BOX_TIMES , BOXES };
	let ( crew , _ ) = crew();
	crew.make_box( "page one" , WRAPPED_KEY_SIZE , &json!( { "most": 4 , "revision": 1 } ) ).unwrap();
	let host = crew.host();
	let database = &host.instance.database;
	let said = || {
		let input = json!( { "collection": "cards" , "doc": "a" } );
		host.send( "boxes.list" , &input ).unwrap()[ "items" ][ 0 ][ "count" ].as_u64().unwrap()
	};
	let there = || {
		database.view( |tx| tx.places( BOX_ENTRIES , &[] , None , usize::MAX ) ).unwrap().len() as u64
	};
	let forget = || {
		database
			.update( |tx| {
				let mut one: Value = tx.get( BOXES , DROP.as_bytes() )?.unwrap();
				one.as_object_mut().unwrap().remove( "there" ).unwrap();
				tx.delete_all( BOX_TIMES , DROP.as_bytes() )?;
				tx.put( BOXES , DROP.as_bytes() , &one )
			})
			.unwrap();
	};
	let add = |id: Uuid| {
		let input =
			json!( { "id": id.to_string() , "sealed": text_of( &[ 5; BOX_GROWS + 20 ] ) } );
		host.send_as( &format!( "send {DROP}" ) , "entries.add" , &input )
	};
	let remove = |ids: &[ Uuid ]| {
		let ids: Vec<_> = ids.iter().map( ToString::to_string ).collect();
		host.send( "entries.delete" , &json!( { "box": DROP.to_string() , "ids": ids } ) ).unwrap();
	};
	let ids: Vec<_> = ( 0..4 ).map( |_| Uuid::random() ).collect();
	add( ids[ 0 ] ).unwrap();
	// The browser sends it again, as it did not hear the answer.
	drop( add( ids[ 0 ] ) );
	add( ids[ 1 ] ).unwrap();
	assert_eq!( ( said() , there() ) , ( 2 , 2 ) );
	forget();
	assert_eq!( said() , 2 );
	add( ids[ 2 ] ).unwrap();
	assert_eq!( ( said() , there() ) , ( 3 , 3 ) );
	forget();
	remove( &ids[ ..1 ] );
	assert_eq!( ( said() , there() ) , ( 2 , 2 ) );
	add( ids[ 0 ] ).unwrap();
	add( ids[ 3 ] ).unwrap();
	assert_eq!( code( add( Uuid::random() ) ) , "not_allowed" );
	// One that is named twice, and one that is not there.
	remove( &[ ids[ 1 ] , ids[ 1 ] , Uuid::random() ] );
	assert_eq!( ( said() , there() ) , ( 3 , 3 ) );
	add( ids[ 1 ] ).unwrap();
	assert_eq!( code( add( Uuid::random() ) ) , "not_allowed" );
	// Each is found by its time, and nothing that is gone.
	let named = |bucket , at: usize| {
		let all = database.view( |tx| tx.places( bucket , &[] , None , usize::MAX ) ).unwrap();
		all.into_iter()
			.map( |place| place[ at.. ].to_vec() )
			.collect::<std::collections::BTreeSet<_>>()
	};
	assert_eq!( named( BOX_TIMES , 24 ) , named( BOX_ENTRIES , 16 ) );
	// Also in a box from before that, without another entry.
	forget();
	assert!( named( BOX_TIMES , 24 ).is_empty() );
	let cards = host.instance.collections.all().into_iter().find( |one| one.name == "cards" );
	let cards = cards.unwrap().id;
	let looked = crate::links::Looked::at( database , cards ).unwrap();
	assert_eq!( named( BOX_TIMES , 24 ) , named( BOX_ENTRIES , 16 ) );
	let kept: Value = database.view( |tx| tx.get( BOXES , DROP.as_bytes() ) ).unwrap().unwrap();
	assert_eq!( kept[ "there" ][ "count" ] , json!( 4 ) );
	// What comes after a look belongs to the next one, so that nothing in another box is missed.
	let since = |looked| {
		let place = ( cards , ONE );
		let all = database.view( |tx| {
			crate::links::entries_since( tx , &host.instance , place , looked , Timestamp::UNIX_EPOCH )
		});
		all.unwrap().len()
	};
	remove( &ids[ ..1 ] );
	add( ids[ 0 ] ).unwrap();
	assert_eq!( since( &looked ) , 3 );
	assert_eq!( since( &crate::links::Looked::at( database , cards ).unwrap() ) , 4 );
}

#[ test ]
fn a_box_goes_with_its_doc() {
	use crate::store::{ BOX_ENTRIES , BOXES };
	let host = Host::new();
	let make = |doc: &str| {
		host.card( doc , &json!( {} ) );
		let id = Uuid::random();
		let input = json!( {
			"collection": "cards" , "doc": doc , "id": id.to_string() , "public": public() ,
			"key": text_of( &[ 1; KEY_SIZE ] ) ,
		});
		host.send( "boxes.make" , &input ).unwrap();
		let entry = json!( { "id": Uuid::random().to_string() , "sealed": text_of( &[ 5; BOX_GROWS + 20 ] ) } );
		host.send_as( &format!( "send {id}" ) , "entries.add" , &entry ).unwrap();
	};
	let there = || {
		let count = |bucket| {
			host.instance
				.database
				.view( |tx| tx.places( bucket , &[] , None , usize::MAX ) )
				.unwrap()
				.len()
		};
		( count( BOXES ) , count( BOX_ENTRIES ) )
	};
	for doc in [ "a" , "b" , "c" , "d" ] {
		make( doc );
	}
	make( "e" );
	assert_eq!( there() , ( 5 , 5 ) );
	for doc in [ "a" , "b" , "c" ] {
		host.send( "docs.delete" , &json!( { "collection": "cards" , "id": doc } ) ).unwrap();
	}
	host.send( "docs.purge" , &json!( { "collection": "cards" , "id": "a" } ) ).unwrap();
	assert_eq!( there() , ( 4 , 4 ) );
	// Two in one transaction.
	host.send( "docs.purge" , &json!( { "collection": "cards" , "all": true } ) ).unwrap();
	assert_eq!( there() , ( 2 , 2 ) );
}

/// Makes a box for a doc of `cards` that is not end-to-end.
pub fn open_box( host: &Host , doc: &str ) -> Uuid {
	let id = Uuid::random();
	let input = json!( {
		"collection": "cards" , "doc": doc , "id": id.to_string() , "public": public() ,
		"key": text_of( &[ 1; KEY_SIZE ] ) ,
	});
	host.send( "boxes.make" , &input ).unwrap();
	id
}

pub fn put_into( host: &Host , drop: Uuid ) {
	let input = json!( { "id": Uuid::random().to_string() , "sealed": text_of( &[ 5; BOX_GROWS + 20 ] ) } );
	host.send_as( &format!( "send {drop}" ) , "entries.add" , &input ).unwrap();
}

/// Each use of a box reads all that there are, so nobody can have more and more of them.
#[ test ]
fn an_account_has_only_so_many_boxes() {
	use crate::store::BOXES;
	let host = Host::new();
	host.card( "a" , &json!( {} ) );
	let ( first , database ) = ( open_box( &host , "a" ) , &host.instance.database );
	let again = json!( {
		"collection": "cards" , "doc": "a" , "id": first.to_string() , "public": public() ,
		"key": text_of( &[ 1; KEY_SIZE ] ) ,
	});
	let failure = host.send( "boxes.make" , &again ).unwrap_err();
	assert_eq!( failure.message , "There is such a box already." );
	let fill = |by: Uuid , count: usize| {
		let add = |tx: &crate::store::WriteTx| {
			let mut one: Value = tx.get( BOXES , first.as_bytes() )?.unwrap();
			one[ "by" ] = by.to_string().into();
			for _ in 0..count {
				one[ "doc" ] = Uuid::random().to_string().into();
				tx.put( BOXES , Uuid::random().as_bytes() , &one )?;
			}
			Ok( () )
		};
		database.update( add ).unwrap();
	};
	fill( OTHER , 1000 );
	fill( ONE , 998 );
	open_box( &host , "a" );
	let mut next = again;
	next[ "id" ] = Uuid::random().to_string().into();
	let failure = host.send( "boxes.make" , &next ).unwrap_err();
	assert_eq!( failure.message , "One account can have 1000 boxes." );
}
