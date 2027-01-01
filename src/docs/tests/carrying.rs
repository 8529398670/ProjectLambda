//! Docs that go to another place, with what hangs on them.

use std::collections::{ BTreeMap , BTreeSet };

use super::files::Own;
use super::sealed::{ A , Shell };
use super::*;
use crate::docs::carrying::{ Left , Resigned , Route };
use crate::docs::copies::Kept;
use crate::encryption::{ DocChange , Statement , WRAPPED_KEY_SIZE };
use crate::people::Instance;
use crate::store::{ ACTIONS_OF_DOC , CARRIED , COPIES , DOC_BODY , DOC_IDS , DOC_META , FILES };

/// Who has the docs there.
const NEW: Uuid = Uuid( [ 20; 16 ] );
const MOVE: Uuid = Uuid( [ 21; 16 ] );

/// Another instance of the same host, with the same collections.
struct There {
	folder: TempDir ,
	instance: Instance ,
	docs: Arc<Docs> ,
}

impl There {
	fn beside( host: &Host ) -> Self {
		let folder = TempDir::new().unwrap();
		let keys = HostKeys::new( Key::from_hex( &"07".repeat( 32 ) ).unwrap() );
		let instance = Instance::at( folder.path() , ( Uuid( [ 22; 16 ] ) , "There" ) , &keys ).unwrap();
		for one in [ "cards" , "boards" , "reports" ] {
			let text = format!( "name: {one}\nnew_docs: {{encryption: host-readable}}" );
			instance.collections.add( &text , &instance.database ).unwrap();
		}
		let space = Space::new( folder.path() , GB , Arc::new( ProcessRunner::default() ) );
		let settings = Settings {
			data_dir: folder.path().to_owned() ,
			space ,
			limits: LIMITS ,
			time: LONGEST ,
		};
		Self { docs: Docs::new( settings , Arc::clone( &host.people ) ) , folder , instance }
	}

	fn route<'a>( &'a self , host: &'a Host ) -> Route<'a> {
		let of = |instance: &Instance , name: &str| instance.collections.find( name ).unwrap().id;
		let pairs = [ "cards" , "boards" , "reports" ];
		Route {
			id: MOVE ,
			from: &host.instance ,
			to: &self.instance ,
			collections: pairs
				.map( |one| ( of( &host.instance , one ) , of( &self.instance , one ) ) )
				.into() ,
			accounts: BTreeMap::from( [ ( ONE , NEW ) ] ) ,
			owners: BTreeSet::from( [ ONE ] ) ,
			lists: BTreeSet::new() ,
			group: None ,
			is_hidden: false ,
			is_copy: false ,
		}
	}

	/// Carries, and gives how many docs and which files.
	fn carry( &self , host: &Host ) -> ( u64 , Vec<Uuid> ) {
		let files = Mutex::new( Vec::new() );
		let link = |file| {
			files.lock().unwrap().push( file );
			Ok( () )
		};
		let count = self.docs.carry( &self.route( host ) , &link ).unwrap();
		( count , files.into_inner().unwrap() )
	}

	fn docs_left( &self , host: &Host ) -> Left {
		self.route( host ).count_left().unwrap()
	}

	/// The data of a card there, by its ID.
	fn data( &self , id: &str ) -> Option<Value> {
		let cards = self.instance.collections.find( "cards" ).unwrap().id;
		let read = |tx: &Tx| {
			let Some( ( doc , meta ) ) = find( tx , &self.instance , cards , id )? else {
				return Ok( None );
			};
			assert_eq!( meta.owner , NEW );
			Ok( Some( read_data( tx , &self.instance , cards , doc , &meta )?.0 ) )
		};
		let found = self.instance.database.view( read ).unwrap();
		found.map( |data| serde_json::from_str( &Json::Object( data ).to_string() ).unwrap() )
	}
}

/// How much there is of docs, old copies and history.
fn count( instance: &Instance ) -> [ usize; 6 ] {
	let count = |tx: &Tx| {
		Ok( [
			tx.all::<Meta>( DOC_META )?.len() ,
			tx.all::<Uuid>( DOC_IDS )?.len() ,
			tx.all::<Kept>( COPIES )?.len() ,
			tx.all::<Uuid>( ACTIONS_OF_DOC )?.len() ,
			tx.all::<Value>( CARRIED )?.len() ,
			tx.all::<Meta>( DOC_META )?
				.iter()
				.map( |( place , _ )| tx.size_of( DOC_BODY , place ).unwrap() as usize )
				.sum() ,
		])
	};
	instance.database.view( count ).unwrap()
}

fn set( host: &Host , id: &str , fields: &Value ) {
	let input = json!( { "collection": "cards" , "id": id , "fields": fields } );
	host.send( "docs.set" , &input ).unwrap();
}

#[ test ]
fn docs_arrive_as_they_are() {
	let host = Host::new();
	let there = There::beside( &host );
	for id in [ "a" , "b" , "c" ] {
		host.card( id , &json!( { "title": id } ) );
	}
	let in_cards = |key: &str , id: &str| json!( { "collection": "cards" , "id": id , "data": { "of": key } } );
	// Somebody else's stays.
	host.send_as( "page two" , "docs.create" , &in_cards( "two" , "theirs" ) ).unwrap();
	host.send( "docs.delete" , &json!( { "collection": "cards" , "id": "b" } ) ).unwrap();
	let was = count( &host.instance );
	assert_eq!( there.carry( &host ).0 , 3 );
	assert_eq!( count( &host.instance ) , was , "nothing is taken from the old place" );
	assert_eq!( there.data( "a" ) , Some( json!( { "title": "a" } ) ) );
	assert_eq!( there.data( "theirs" ) , None );
	let arrived = count( &there.instance );
	assert_eq!( ( arrived[ 0 ] , arrived[ 4 ] ) , ( 3 , 3 ) );
	assert_eq!( arrived[ 2 ] , was[ 2 ] );
	assert!( arrived[ 3 ] >= 4 , "the history came along" );

	// Nothing is done twice, and only what changed is done again.
	assert_eq!( there.carry( &host ).0 , 0 );
	set( &host , "a" , &json!( { "title": "newer" } ) );
	host.card( "d" , &json!( {} ) );
	assert_eq!( there.docs_left( &host ) , Left { host: 2 , browser: 0 } );
	assert_eq!( there.carry( &host ).0 , 2 );
	assert_eq!( there.data( "a" ) , Some( json!( { "title": "newer" } ) ) );

	there.docs.clear( &there.route( &host ) ).unwrap();
	assert_eq!( count( &there.instance )[ 4 ] , 0 );
	assert_eq!( count( &host.instance )[ 0 ] , 1 , "only that of the other account is left" );
	assert_eq!( there.data( "c" ) , Some( json!( { "title": "c" } ) ) );
}

#[ test ]
fn giving_up_leaves_nothing() {
	let host = Host::new();
	let there = There::beside( &host );
	let empty = count( &there.instance );
	for id in [ "a" , "b" ] {
		host.card( id , &json!( { "title": id } ) );
		set( &host , id , &json!( { "more": 1 } ) );
	}
	let was = count( &host.instance );
	there.carry( &host );
	there.docs.give_up( &there.route( &host ) ).unwrap();
	assert_eq!( count( &there.instance ) , empty );
	assert_eq!( count( &host.instance ) , was );
	// It can be begun again.
	assert_eq!( there.carry( &host ).0 , 2 );
}

#[ test ]
fn a_taken_id_becomes_the_uuid() {
	let host = Host::new();
	let there = There::beside( &host );
	host.card( "a" , &json!( { "title": "first" } ) );
	there.carry( &host );
	let route = Route { id: Uuid( [ 23; 16 ] ) , ..there.route( &host ) };
	// What was there before stays as it is, and so does the same doc of another move.
	let error = there.docs.carry( &route , &|_| Ok( () ) ).unwrap_err();
	assert!( error.to_string().contains( "there already" ) , "{error:#}" );
	assert_eq!( there.data( "a" ) , Some( json!( { "title": "first" } ) ) );

	let other = Host::new();
	other.card( "a" , &json!( { "title": "second" } ) );
	assert_eq!( there.carry( &other ).0 , 1 );
	assert_eq!( there.data( "a" ) , Some( json!( { "title": "first" } ) ) );
	assert_eq!( count( &there.instance )[ 0 ] , 2 );
}

#[ test ]
fn files_come_along() {
	let host = Host::new();
	let there = There::beside( &host );
	host.card( "a" , &json!( {} ) );
	let own = Own::new( 2500 );
	host.upload( &own , &own.start( "a" ) );
	let ( count , files ) = there.carry( &host );
	assert_eq!( ( count , files.len() ) , ( 1 , 1 ) );
	let has = |instance: &Instance| {
		instance.database.view( |tx| tx.get::<Value>( FILES , files[ 0 ].as_bytes() ) ).unwrap()
	};
	assert!( has( &there.instance ).is_some_and( |record| record[ "account" ] == json!( NEW ) ) );
	there.docs.give_up( &there.route( &host ) ).unwrap();
	assert!( has( &there.instance ).is_none() && has( &host.instance ).is_some() );
	assert!( there.folder.path().exists() );
}

/// Signs a doc of a shell for the other place.
fn signed( shell: &Shell , there: &There , by: &SignKey , revision: u64 ) -> Resigned {
	let to = there.instance.collections.find( "cards" ).unwrap().id;
	let ( meta , body ) = shell
		.host
		.instance
		.database
		.view( |tx| {
			let place = doc_place( shell.cards , A );
			Ok( ( tx.get::<Meta>( DOC_META , &place )?.unwrap() , tx.body( &place )?.unwrap() ) )
		})
		.unwrap();
	let key = vec![ 5; WRAPPED_KEY_SIZE ];
	let change = DocChange {
		instance: there.instance.id ,
		collection: to ,
		doc: A ,
		account: NEW ,
		revision ,
		deleted: false ,
		action: meta.action ,
		key_number: 1 ,
		key: &key ,
		body: &body ,
		files_keys: &[] ,
		id: &meta.id ,
	};
	let signature = by.sign( &Statement::doc_change( &change ) );
	Resigned {
		doc: A ,
		collection: shell.cards ,
		revision ,
		account: NEW ,
		key_number: 1 ,
		key ,
		files_keys: None ,
		signature: signature.to_vec() ,
		list: None ,
	}
}

#[ test ]
fn a_browser_signs_what_the_host_cannot_read() {
	let shell = Shell::new();
	let there = There::beside( &shell.host );
	shell.put( "a" , A , 1 , false ).unwrap();
	shell.put( "a" , A , 2 , false ).unwrap();
	// The host carries none of it by itself.
	assert_eq!( there.carry( &shell.host ).0 , 0 );
	assert_eq!( there.docs_left( &shell.host ) , Left { host: 0 , browser: 1 } );
	let key = SignKey::random();
	let put = |one: &Resigned| {
		let route = there.route( &shell.host );
		let done =
			there.docs
				.carry_signed( &route , std::slice::from_ref( one ) , &key.public() , &|_| Ok( () ) );
		done.err().map( |error| error.downcast::<Failure>().unwrap().code.into_owned() )
	};
	let code = put( &signed( &shell , &there , &SignKey::random() , 2 ) );
	assert_eq!( code.as_deref() , Some( "bad_signature" ) );
	assert_eq!( put( &signed( &shell , &there , &key , 1 ) ).as_deref() , Some( "changed" ) );
	assert_eq!( count( &there.instance )[ 0 ] , 0 );
	let good = signed( &shell , &there , &key , 2 );
	assert_eq!( put( &good ) , None );
	assert_eq!( there.docs_left( &shell.host ) , Left::default() );
	// A change in the old place meanwhile makes it due again, and the old signature is refused.
	shell.put( "a" , A , 3 , false ).unwrap();
	assert_eq!( there.docs_left( &shell.host ) , Left { host: 0 , browser: 1 } );
	assert_eq!( put( &good ).as_deref() , Some( "changed" ) );
	assert_eq!( put( &signed( &shell , &there , &key , 3 ) ) , None );
	let copies = there.instance.database.view( |tx| tx.all::<Kept>( COPIES ) ).unwrap();
	let old = shell.host.instance.database.view( |tx| tx.all::<Kept>( COPIES ) ).unwrap();
	assert_eq!( copies.len() , old.len() );
	for ( _ , kept ) in copies {
		let place = kept.meta.signed_in.unwrap();
		assert_eq!(
			( place.instance , place.collection , place.account ) ,
			( shell.host.instance.id , shell.cards , ONE )
		);
	}
}

#[ test ]
fn whoever_is_there_already_sees_them_once_they_count() {
	let host = Host::new();
	let there = There::beside( &host );
	let route = Route { is_hidden: true , ..there.route( &host ) };
	for id in [ "a" , "b" ] {
		host.card( id , &json!( { "title": id } ) );
	}
	assert_eq!( there.docs.carry( &route , &|_| Ok( () ) ).unwrap() , 2 );
	let cards = there.instance.collections.find( "cards" ).unwrap().id;
	let seen = || {
		let read = |tx: &Tx| {
			let sight = Sight::new( tx , NEW );
			let all = tx.list::<Meta>( DOC_META , cards.as_bytes() , None , 9 )?;
			let newest = all.iter().map( |( _ , meta )| meta.change ).min();
			let seen = all.iter().filter( |( _ , meta )| knows( &sight , meta ).unwrap() ).count();
			Ok( ( seen , newest.unwrap() ) )
		};
		there.instance.database.view( read ).unwrap()
	};
	let ( before , numbered ) = seen();
	assert_eq!( before , 0 );
	route.count().unwrap();
	assert_eq!( seen().0 , 2 , "all of them at once" );
	there.docs.clear( &route ).unwrap();
	let ( after , renumbered ) = seen();
	assert_eq!( after , 2 );
	assert!( renumbered > numbered + 1 , "a tab that had every change hears of them" );
	assert_eq!( count( &there.instance )[ 4 ] , 0 , "no mark and no note is left" );
}
