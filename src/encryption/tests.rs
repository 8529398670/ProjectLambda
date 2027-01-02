use std::collections::HashSet;
use std::path::Path;

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;

use super::boxes::{ open_box , seal_box };
use super::files::{
	LABEL_FILE_BOX , LABEL_FILE_PART , LABEL_FILE_PHRASE , PHRASE_COST , box_fields , part_fields ,
	phrase_fields , phrase_key ,
};
use super::sealing::{
	LABEL_DOC_BODY , LABEL_DOC_KEY , LABEL_RECORD , body_fields , event_fields , open , seal ,
};
use super::signing::signed_bytes;
use super::subkeys::{ instance_root , subkey };
use super::*;

fn hex( text: &str ) -> Vec<u8> {
	let digit = |at: usize| u8::from_str_radix( &text[ at..at + 2 ] , 16 ).unwrap();
	( 0..text.len() ).step_by( 2 ).map( digit ).collect()
}

fn id( first: u8 ) -> Uuid {
	let mut bytes = [ 0; 16 ];
	bytes[ 0 ] = first;
	Uuid( bytes )
}

#[ test ]
fn known_answers() {
	let known: serde_json::Value =
		serde_json::from_str( include_str!( "../../tests/vectors.json" ) ).unwrap();
	let raw = |name: &str| hex( known[ name ].as_str().unwrap() );
	let secret = Key( raw( "secret_key" ).try_into().unwrap() );
	let instance = Uuid::from_slice( &raw( "instance" ) ).unwrap();
	let doc = Uuid::from_slice( &raw( "doc" ) ).unwrap();
	let doc_key = DocKey( Key( raw( "doc_key" ).try_into().unwrap() ) );
	let nonce = raw( "nonce" ).try_into().unwrap();
	let revision = known[ "revision" ].as_u64().unwrap();
	let body = known[ "body" ].as_str().unwrap().as_bytes();

	let host = HostKeys::new( secret.clone() );
	let keys = host.instance( instance );
	assert_eq!( host.records.0.0.to_vec() , raw( "host_records" ) );
	assert_eq!( instance_root( &secret , instance ).0.to_vec() , raw( "instance_root" ) );
	assert_eq!( keys.doc_keys.0.0.to_vec() , raw( "doc_keys" ) );
	let wrapped = seal( &keys.doc_keys.0 , nonce , LABEL_DOC_KEY , doc.as_bytes() , &doc_key.0.0 );
	assert_eq!( wrapped , raw( "wrapped_doc_key" ) );
	let sealed = seal( &doc_key.0 , nonce , LABEL_DOC_BODY , &body_fields( doc , revision ) , body );
	assert_eq!( sealed , raw( "sealed_body" ) );

	let opened = unwrap_doc_key( &keys.doc_keys , doc , &wrapped ).unwrap();
	assert!( opened == doc_key );
	assert_eq!( open_body( &opened , doc , revision , &sealed ).unwrap() , body );
}

#[ test ]
fn every_changed_bit_is_refused() {
	let key = RecordKey( Key::random() );
	let open = |sealed: &[ u8 ]| open_record( &key , "people" , b"place" , sealed );
	let sealed = seal_record( &key , "people" , b"place" , b"value" );
	assert_eq!( open( &sealed ).unwrap() , b"value" );
	for index in 0..sealed.len() {
		for bit in 0..8 {
			let mut changed = sealed.clone();
			changed[ index ] ^= 1 << bit;
			assert_eq!( open( &changed ) , Err( CannotOpen ) , "byte {index} bit {bit}" );
		}
		assert_eq!( open( &sealed[ ..index ] ) , Err( CannotOpen ) , "{index} bytes" );
	}
	assert_eq!( open( &[ sealed.as_slice() , &[ 0 ] ].concat() ) , Err( CannotOpen ) );
	assert_eq!( open( &[ 0; 100 ] ) , Err( CannotOpen ) );
	for algorithm in 0..=255 {
		let mut changed = sealed.clone();
		changed[ 0 ] = algorithm;
		assert_eq!( open( &changed ).is_ok() , algorithm == 1 , "algorithm {algorithm}" );
	}
}

#[ test ]
fn nothing_opens_in_another_place() {
	let host = HostKeys::new( Key::random() );
	let ( doc , other ) = ( Uuid::random() , Uuid::random() );
	let sealed = seal_record( &host.records , "people" , b"place" , b"value" );
	for ( key , bucket , place ) in [
		( &host.records , "links" , b"place".as_slice() ) ,
		( &host.records , "people" , b"other" ) ,
		( &host.records , "peoplep" , b"lace" ) ,
		( &host.instance( doc ).records , "people" , b"place" ) ,
	] {
		assert_eq!( open_record( key , bucket , place , &sealed ) , Err( CannotOpen ) , "{bucket}" );
	}

	let key = DocKey::random();
	let body = seal_body( &key , doc , 3 , b"{}" );
	assert!( open_body( &key , doc , 3 , &body ).is_ok() );
	assert!( open_body( &key , other , 3 , &body ).is_err() );
	assert!( open_body( &key , doc , 2 , &body ).is_err() );
	assert!( open_body( &DocKey::random() , doc , 3 , &body ).is_err() );
	// The same key and fields, so only the label differs.
	assert!( open( &key.0 , LABEL_RECORD , &body_fields( doc , 3 ) , &body ).is_err() );

	let wrapped = wrap_doc_key( &host.instance( doc ).doc_keys , doc , &key );
	assert!( unwrap_doc_key( &host.instance( doc ).doc_keys , doc , &wrapped ).is_ok() );
	assert!( unwrap_doc_key( &host.instance( doc ).doc_keys , other , &wrapped ).is_err() );
	assert!( unwrap_doc_key( &host.instance( other ).doc_keys , doc , &wrapped ).is_err() );
}

#[ test ]
fn keys_of_files_open_in_one_place() {
	let ( doc , other ) = ( Uuid::random() , Uuid::random() );
	let ( key , next , own ) = ( DocKey::random() , DocKey::random() , FileKey::random() );
	let files = FilesKey::of( &key );
	assert!( files != FilesKey::of( &next ) );
	let older = [ files.clone() , FilesKey::of( &DocKey::random() ) ];
	for keys in [ &older[ ..1 ] , &older[ .. ] ] {
		let wrapped = wrap_files_keys( &next , doc , keys );
		assert!( unwrap_files_keys( &next , doc , &wrapped ).unwrap() == keys );
		assert_eq!( count_files_keys( wrapped.len() ) , Some( keys.len() as u64 ) );
		assert_eq!( count_files_keys( wrapped.len() - 1 ) , None );
		assert!( unwrap_files_keys( &next , other , &wrapped ).is_err() );
		assert!( unwrap_files_keys( &key , doc , &wrapped ).is_err() );
	}
	assert_eq!( count_files_keys( wrap_files_keys( &next , doc , &[] ).len() ) , None );

	let file = own.id();
	assert_ne!( file , FileKey::random().id() );
	let wrapped = wrap_file_key( &files , doc , file , &own );
	assert!( unwrap_file_key( &files , doc , file , &wrapped ).unwrap() == own );
	assert!( unwrap_file_key( &files , other , file , &wrapped ).is_err() );
	assert!( unwrap_file_key( &files , doc , other , &wrapped ).is_err() );
	assert!( unwrap_file_key( &older[ 1 ] , doc , file , &wrapped ).is_err() );
	let info = seal_file_info( &own , file , b"{}" );
	assert!( open_file_info( &own , other , &info ).is_err() );
	assert!( open_piece( &own , file , 0 , &info ).is_err() );
	let raw = URL_SAFE_NO_PAD.decode( own.reveal() ).unwrap();
	assert!( FileKey::read( raw ).unwrap() == own );

	let known = vectors();
	let line = lines( &known , "subkeys" ).iter().find( |line| line[ "label" ] == "file.id" ).unwrap();
	let id = FileKey( self::key( line , "parent" ) ).id();
	assert_eq!( id.as_bytes() , &self::raw( line , "key" )[ ..16 ] );
}

#[ test ]
fn sealing_twice_gives_two_values() {
	let ( key , doc ) = ( DocKey::random() , Uuid::random() );
	assert_ne!( seal_body( &key , doc , 1 , b"" ) , seal_body( &key , doc , 1 , b"" ) );
	assert_eq!( open_body( &key , doc , 1 , &seal_body( &key , doc , 1 , b"" ) ).unwrap() , b"" );
	assert_ne!( random::<32>() , random::<32>() );
}

#[ test ]
fn every_subkey_is_different() {
	let host = HostKeys::new( Key( [ 1; 32 ] ) );
	let mut seen = HashSet::from( [ [ 1; 32 ] , host.records.0.0 , host.page_files.0.0 , host.csrf.0.0 ] );
	let signers = [ ( 1 , 1 ) , ( 1 , 2 ) , ( 2 , 1 ) ].map( |( instance , lambda )| {
		host.instance( id( instance ) ).lambda( id( lambda ) ).public().fingerprint()
	});
	assert_eq!( HashSet::from( signers ).len() , 3 );
	for first in [ 1 , 2 ] {
		let keys = host.instance( id( first ) );
		seen.extend( [ keys.records.0.0 , keys.doc_ids.0.0 , keys.doc_keys.0.0 ] );
	}
	assert_eq!( seen.len() , 10 );
}

#[ test ]
fn keys_never_show() {
	let key = Key( [ 0xab; 32 ] );
	let host = HostKeys::new( key.clone() );
	let doc_key = DocKey( key );
	for text in [ format!( "{host:?}{host:#?}" ) , format!( "{:?}{doc_key:?}" , host.instance( id( 1 ) ) ) ] {
		assert!( text.contains( "[key]" ) );
		assert!( !text.contains( "171" ) && !text.contains( |letter: char| letter.is_ascii_digit() ) );
	}
}

#[ test ]
fn hashes() {
	let secret = random();
	let kept = SecretHash::of( &secret );
	assert!( kept.matches( &secret ) && !kept.matches( &random() ) );
	let written = serde_json::to_string( &kept ).unwrap();
	assert!( serde_json::from_str::<SecretHash>( &written ).unwrap().matches( &secret ) );
	assert!( serde_json::from_str::<SecretHash>( "\"AAAA\"" ).is_err() );

	let host = HostKeys::new( Key( [ 1; 32 ] ) );
	let ( first , second ) = ( host.instance( id( 1 ) ).doc_ids , host.instance( id( 2 ) ).doc_ids );
	assert_eq!( hash_doc_id( &first , "k7" ) , hash_doc_id( &first , "k7" ) );
	assert_ne!( hash_doc_id( &first , "k7" ) , hash_doc_id( &second , "k7" ) );

	let token = csrf_token( &host.csrf , id( 1 ) );
	assert!( good_csrf_token( &host.csrf , id( 1 ) , &token ) );
	for bad in [ "" , &token[ 1.. ] , &format!( "{token}a" ) , &csrf_token( &host.csrf , id( 2 ) ) ] {
		assert!( !good_csrf_token( &host.csrf , id( 1 ) , bad ) );
	}
}

#[ test ]
fn uuids() {
	let id = Uuid::random();
	let text = id.to_string();
	assert_eq!( ( id.0[ 6 ] >> 4 , id.0[ 8 ] >> 6 , text.len() ) , ( 4 , 2 , 36 ) );
	assert_eq!( text.parse() , Ok( id ) );
	assert_eq!( serde_json::to_string( &id ).unwrap() , format!( "\"{text}\"" ) );
	let good = "0b8e7c9e-5a43-4a39-9f0c-0a4b6f1f2c11";
	assert_eq!( good.parse::<Uuid>().unwrap().to_string() , good );
	for bad in [
		"" ,
		&good.to_uppercase() ,
		&good.replace( '-' , "" ) ,
		&format!( "{{{}}}" , &good[ 1..35 ] ) ,
		&format!( "{good} " ) ,
		&good.replacen( '-' , "0" , 1 ) ,
		&good.replacen( '0' , "g" , 1 ) ,
		"0b8e7c9e5-a43-4a39-9f0c-0a4b6f1f2c11" ,
		"éb8e7c9e-5a43-4a39-9f0c-0a4b6f1f2c1" ,
	] {
		assert_eq!( bad.parse::<Uuid>() , Err( NotUuid ) , "{bad}" );
	}
}

/// One module to read is only worth something if no other one can seal or draw
/// anything by itself.
#[ test ]
fn only_this_module_uses_crypto() {
	fn check( folder: &Path , seen: &mut usize ) {
		for entry in folder.read_dir().unwrap() {
			let path = entry.unwrap().path();
			if path.is_dir() {
				if !path.ends_with( "src/encryption" ) {
					check( &path , seen );
				}
				continue;
			}
			// Finder leaves files of its own in folders it was used on.
			if path.extension().is_none_or( |ending| ending != "rs" ) {
				continue;
			}
			*seen += 1;
			let source = std::fs::read_to_string( &path ).unwrap();
			for name in [
				"chacha20poly1305" ,
				"blake2" ,
				"getrandom" ,
				"subtle" ,
				"rand" ,
				"sha2" ,
				"md5" ,
				"x_wing" ,
				"ed25519_dalek" ,
			] {
				let used = source.contains( &format!( "{name}::" ) );
				assert!( !used , "{} uses {name}" , path.display() );
			}
		}
	}
	let mut seen = 0;
	check( &Path::new( env!( "CARGO_MANIFEST_DIR" ) ).join( "src" ) , &mut seen );
	assert!( seen > 5 );
}

#[ test ]
fn page_file_secrets() {
	let keys = HostKeys::new( Key::random() ).page_files;
	let ( session , page , version ) = ( Uuid::random() , Uuid::random() , Uuid::random() );
	let secret = page_file_secret( &keys , session , page , version );
	assert_eq!( read_page_file_secret( &keys , &secret ) , Some( [ session , page , version ] ) );
	assert_eq!( page_file_secret( &keys , session , page , version ) , secret );
	let swapped = page_file_secret( &keys , page , session , version );
	assert_eq!( read_page_file_secret( &keys , &swapped ) , Some( [ page , session , version ] ) );
	let mixed = format!( "{}{}" , &swapped[ ..64 ] , &secret[ 64.. ] );
	for bad in [ "" , "a" , &secret[ ..106 ] , &mixed , &format!( "{secret}=" ) ] {
		assert_eq!( read_page_file_secret( &keys , bad ) , None , "{bad}" );
	}
	let other = HostKeys::new( Key::random() ).page_files;
	assert_eq!( read_page_file_secret( &other , &secret ) , None );
}

fn vectors() -> serde_json::Value {
	serde_json::from_str( include_str!( "../../tests/vectors.json" ) ).unwrap()
}

/// The lines of one part of the known answers.
fn lines<'a>( known: &'a serde_json::Value , part: &str ) -> &'a [ serde_json::Value ] {
	known[ part ].as_array().unwrap()
}

fn text<'a>( line: &'a serde_json::Value , name: &str ) -> &'a str {
	line[ name ].as_str().unwrap()
}

fn raw( line: &serde_json::Value , name: &str ) -> Vec<u8> {
	hex( text( line , name ) )
}

fn key( line: &serde_json::Value , name: &str ) -> Key {
	Key( raw( line , name ).try_into().unwrap() )
}

fn uuid( value: &serde_json::Value ) -> Uuid {
	value.as_str().unwrap().parse().unwrap()
}

#[ test ]
fn known_subkeys() {
	let known = vectors();
	for line in lines( &known , "subkeys" ) {
		let of = line[ "of" ].as_str().map( |id| id.parse().unwrap() );
		let made = subkey( &key( line , "parent" ) , text( line , "label" ) , of );
		assert!( made == key( line , "key" ) , "{line}" );
	}
	assert_eq!( lines( &known , "subkeys" ).len() , 24 );

	// The two that the host makes itself.
	let host = HostKeys::new( key( &known , "secret_key" ) );
	let seed = key( &known[ "subkeys" ][ 0 ] , "key" );
	assert_eq!( host.connections.public() , BoxKey::from_seed( &seed ).public() );
	let line = &known[ "subkeys" ][ 1 ];
	let lambda = host
		.instance( Uuid::from_slice( &raw( &known , "instance" ) ).unwrap() )
		.lambda( uuid( &line[ "of" ] ) );
	assert_eq!( lambda.public() , SignKey::from_seed( &key( line , "key" ) ).public() );
}

#[ test ]
fn known_sealed_values() {
	let known = vectors();
	let mut labels = HashSet::new();
	for line in lines( &known , "sealed" ) {
		let ( key , label , fields ) = ( key( line , "key" ) , text( line , "label" ) , raw( line , "raw" ) );
		let ( value , sealed ) = ( text( line , "value" ).as_bytes() , raw( line , "sealed" ) );
		let nonce = raw( line , "nonce" ).try_into().unwrap();
		assert_eq!( seal( &key , nonce , label , &fields , value ) , sealed , "{label}" );
		assert_eq!( open( &key , label , &fields , &sealed ).unwrap() , value , "{label}" );
		labels.insert( label );
		// The functions that the host uses put the fields together by themselves.
		if let Some( way ) =
			[ Way::ToHost , Way::ToShell ].into_iter().find( |way| way.label() == label )
		{
			let ( connection , number ) =
				( uuid( &line[ "fields" ][ 0 ] ) , line[ "fields" ][ 1 ].as_u64().unwrap() );
			let key = MessageKey( key );
			assert_eq!( open_message( &key , way , connection , number , &sealed ).unwrap() , value );
			assert!( open_message( &key , way , connection , number + 1 , &sealed ).is_err() );
			continue;
		}
		let field = |at: usize| uuid( &line[ "fields" ][ at ] );
		let number = || line[ "fields" ][ 1 ].as_u64().unwrap();
		match label {
			"file.info" => {
				assert_eq!( open_file_info( &FileKey( key ) , field( 0 ) , &sealed ).unwrap() , value );
			}
			"file.piece" => {
				let key = FileKey( key );
				assert_eq!( open_piece( &key , field( 0 ) , number() , &sealed ).unwrap() , value );
				assert!( open_piece( &key , field( 0 ) , number() + 1 , &sealed ).is_err() );
			}
			"doc.undo" => {
				let ( key , doc , action ) = ( DocKey( key ) , field( 0 ) , field( 2 ) );
				let open = |revision| open_note( &key , doc , revision , action , &sealed );
				assert_eq!( open( number() ).unwrap() , value );
				assert!( open( number() + 1 ).is_err() );
				assert!( open_note( &key , doc , number() , doc , &sealed ).is_err() );
			}
			"box.key" => {
				let ( key , doc , drop ) = ( FilesKey( key ) , field( 0 ) , field( 1 ) );
				assert_eq!( open_box_secret( &key , doc , drop , &sealed ).unwrap()[ .. ] , *value );
				assert!( open_box_secret( &key , doc , doc , &sealed ).is_err() );
			}
			"wire.beside" => {
				let key = MessageKey( Key( key.0 ) );
				assert_eq!( open_beside( &key , field( 0 ) , number() , &sealed ).unwrap() , value );
				assert!( open_beside( &key , field( 0 ) , number() + 1 , &sealed ).is_err() );
				let made = seal_beside( &key , field( 0 ) , number() , value );
				assert_eq!( open_beside( &key , field( 0 ) , number() , &made ).unwrap() , value );
			}
			"wire.event" => {
				let last = line[ "fields" ][ 2 ].as_u64().unwrap();
				assert_eq!( event_fields( field( 0 ) , number() , last ) , fields );
			}
			_ => {}
		}
	}
	assert_eq!( labels.len() , 25 );
}

#[ test ]
fn known_boxes() {
	let known = vectors();
	for line in lines( &known , "boxes" ) {
		let ( label , fields ) = ( text( line , "label" ) , raw( line , "raw" ) );
		let ( value , sealed ) = ( text( line , "value" ).as_bytes() , raw( line , "sealed" ) );
		let pair = BoxKey::from_seed( &key( line , "secret" ) );
		let public = pair.public();
		assert_eq!( public.as_bytes() , raw( line , "public" ) );
		let ( randomness , nonce ) = (
			raw( line , "randomness" ).try_into().unwrap() ,
			raw( line , "nonce" ).try_into().unwrap() ,
		);
		assert_eq!(
			seal_box( &public , &randomness , nonce , label , &fields , value ) ,
			sealed ,
			"{label}"
		);
		assert_eq!( open_box( &pair , label , &fields , &sealed ).unwrap() , value , "{label}" );
	}
	assert_eq!( lines( &known , "boxes" ).len() , 15 );
}

#[ test ]
fn known_handshakes() {
	let known = vectors();
	for line in lines( &known , "handshakes" ) {
		let host = BoxKey::from_seed( &key( line , "host_secret" ) );
		let one_time = BoxKey::from_seed( &key( line , "one_time_secret" ) );
		let share = |to: &BoxKey , randomness: &str| {
			to.public().share_from( &raw( line , randomness ).try_into().unwrap() )
		};
		let ( first_carrier , first ) = share( &host , "first_randomness" );
		let ( second_carrier , second ) = share( &one_time , "second_randomness" );
		let sent = [ &[ 1 ] , one_time.public().as_bytes() , &first_carrier ].concat();
		let connection = uuid( &line[ "connection" ] );
		let answered = [ &connection.0[ .. ] , &second_carrier ].concat();
		assert_eq!( ( &sent , &answered ) , ( &raw( line , "sent" ) , &raw( line , "answered" ) ) );
		assert!( host.receive( &first_carrier ).unwrap() == first );
		assert!( one_time.receive( &second_carrier ).unwrap() == second );

		let made = ConnectionKeys::new( &host.public() , &sent , &answered , &first , &second );
		assert_eq!( made.hash.to_vec() , raw( line , "hash" ) );
		assert!( made.to_host.0 == key( line , "to_host" ) );
		assert!( made.to_shell.0 == key( line , "to_shell" ) );
		assert!( !format!( "{made:?}" ).contains( &text( line , "to_host" )[ ..8 ] ) );
	}
	assert_eq!( lines( &known , "handshakes" ).len() , 2 );
}

/// The statements are put together by the host's own functions, and have to give the
/// bytes that libsodium signed.
#[ test ]
fn known_signatures() {
	let known = vectors();
	let mut labels = HashSet::new();
	for line in lines( &known , "signatures" ) {
		let ( label , fields , signature ) =
			( text( line , "label" ) , &line[ "fields" ] , raw( line , "signature" ) );
		let bytes = |at: usize| hex( fields[ at ].as_str().unwrap() );
		let hash = || <[ u8; 32 ]>::try_from( bytes( 0 ) ).unwrap();
		let statement = match label {
			"owner.list" => Statement::owner_list( fields[ 0 ].as_str().unwrap() ) ,
			"person.list" => Statement::person_list( fields[ 0 ].as_str().unwrap() ) ,
			"owner.recovery" => Statement::owner_recovery( fields[ 0 ].as_str().unwrap() ) ,
			"person.voucher" => {
				Statement::person_voucher( uuid( &fields[ 0 ] ) , &bytes( 1 ).try_into().unwrap() )
			}
			"person.public" => Statement::person_public( fields[ 0 ].as_str().unwrap() ) ,
			"person.known" => {
				Statement::person_known( uuid( &fields[ 0 ] ) , &bytes( 1 ).try_into().unwrap() )
			}
			// It is about the sealed value of a link, which is one of the known ones.
			"person.restore" => {
				let is_link = |line: &&serde_json::Value| line[ "label" ] == "person.link";
				let link = raw( lines( &known , "sealed" ).iter().find( is_link ).unwrap() , "sealed" );
				let ends = fields[ 3 ].as_u64().unwrap();
				Statement::person_restore( uuid( &fields[ 0 ] ) , uuid( &fields[ 1 ] ) , &link , ends )
			}
			"account.public" => Statement::account_public( fields[ 0 ].as_str().unwrap() ) ,
			"account.right" => Statement::account_right( fields[ 0 ].as_str().unwrap() ) ,
			"account.rights" => Statement::account_rights( fields[ 0 ].as_str().unwrap() ) ,
			"lambda.permit" => Statement::lambda_permit( fields[ 0 ].as_str().unwrap() ) ,
			"backup.tested" => Statement::backup_tested( fields[ 0 ].as_str().unwrap() ) ,
			"doc.change" => Statement::doc_change( &DocChange {
				instance: uuid( &fields[ 0 ] ) ,
				collection: uuid( &fields[ 1 ] ) ,
				doc: uuid( &fields[ 2 ] ) ,
				account: uuid( &fields[ 3 ] ) ,
				revision: fields[ 4 ].as_u64().unwrap() ,
				deleted: fields[ 5 ].as_bool().unwrap() ,
				action: uuid( &fields[ 6 ] ) ,
				key_number: fields[ 7 ].as_u64().unwrap() ,
				key: &bytes( 8 ) ,
				body: &bytes( 9 ) ,
				files_keys: &bytes( 10 ) ,
				id: fields[ 11 ].as_str().unwrap() ,
			}) ,
			"doc.undo" => Statement::doc_undo( &DocNote {
				instance: uuid( &fields[ 0 ] ) ,
				collection: uuid( &fields[ 1 ] ) ,
				doc: uuid( &fields[ 2 ] ) ,
				account: uuid( &fields[ 3 ] ) ,
				revision: fields[ 4 ].as_u64().unwrap() ,
				action: uuid( &fields[ 5 ] ) ,
				key_number: fields[ 6 ].as_u64().unwrap() ,
				note: b"note" ,
			}) ,
			"doc.shared" => Statement::doc_shared(
				&DocChange {
					instance: uuid( &fields[ 0 ] ) ,
					collection: uuid( &fields[ 1 ] ) ,
					doc: uuid( &fields[ 2 ] ) ,
					account: uuid( &fields[ 3 ] ) ,
					revision: fields[ 7 ].as_u64().unwrap() ,
					deleted: fields[ 8 ].as_bool().unwrap() ,
					action: uuid( &fields[ 9 ] ) ,
					key_number: fields[ 10 ].as_u64().unwrap() ,
					key: &bytes( 11 ) ,
					body: &bytes( 12 ) ,
					files_keys: &bytes( 13 ) ,
					id: fields[ 14 ].as_str().unwrap() ,
				} ,
				UnderList {
					list: uuid( &fields[ 4 ] ) ,
					number: fields[ 5 ].as_u64().unwrap() ,
					secret: fields[ 6 ].as_u64().unwrap() ,
				} ,
			) ,
			"doc.shared-undo" => Statement::doc_shared_undo(
				&DocNote {
					instance: uuid( &fields[ 0 ] ) ,
					collection: uuid( &fields[ 1 ] ) ,
					doc: uuid( &fields[ 2 ] ) ,
					account: uuid( &fields[ 3 ] ) ,
					revision: fields[ 4 ].as_u64().unwrap() ,
					action: uuid( &fields[ 5 ] ) ,
					key_number: fields[ 6 ].as_u64().unwrap() ,
					note: b"note" ,
				} ,
				uuid( &fields[ 8 ] ) ,
				fields[ 9 ].as_u64().unwrap() ,
			) ,
			"list.text" => Statement::list_text( fields[ 0 ].as_str().unwrap() ) ,
			"encryption.pick" => Statement::pick( fields[ 0 ].as_str().unwrap() ) ,
			"merged.into" => Statement::merged_into( fields[ 0 ].as_str().unwrap() ) ,
			"merge.yes" => Statement::merge_yes( uuid( &fields[ 0 ] ) , &bytes( 1 ).try_into().unwrap() ) ,
			// It is about the sealed value of a known box.
			"copy.offer" => {
				let [ offer , from , to ] = [ 0 , 1 , 2 ].map( |at| uuid( &fields[ at ] ) );
				Statement::copy_offer( offer , from , to , fields[ 3 ].as_str().unwrap() )
			}
			"mirror.agree" => {
				let [ mirror , from , to ] = [ 0 , 1 , 2 ].map( |at| uuid( &fields[ at ] ) );
				Statement::mirror_agree( mirror , from , to , fields[ 3 ].as_str().unwrap() )
			}
			"mirror.change" => {
				// The hash is that of a known text.
				let [ mirror , doc , to ] = [ 0 , 1 , 3 ].map( |at| uuid( &fields[ at ] ) );
				Statement::mirror_change( mirror , doc , fields[ 2 ].as_u64().unwrap() , to , b"said" )
			}
			"carry.part" => {
				let is_copy = |line: &&serde_json::Value| line[ "label" ] == "carry.copy";
				let sealed =
					raw( lines( &known , "boxes" ).iter().find( is_copy ).unwrap() , "sealed" );
				let number = fields[ 1 ].as_u64().unwrap();
				Statement::carry_part( uuid( &fields[ 0 ] ) , number , uuid( &fields[ 2 ] ) , &sealed )
			}
			"link.text" => Statement::link_text( fields[ 0 ].as_str().unwrap() ) ,
			"collection.mode" => {
				let number = fields[ 2 ].as_u64().unwrap();
				Statement::collection_mode(
					uuid( &fields[ 0 ] ) ,
					uuid( &fields[ 1 ] ) ,
					number ,
					SignedMode::EndToEnd ,
				)
			}
			"connection.open" => Statement::connection_open( &hash() ) ,
			"holder.sign-in" => {
				let device = BoxPublicKey::read( &bytes( 1 ) ).unwrap();
				Statement::holder_sign_in(
					&hash() ,
					&device ,
					&SignPublicKey::read( &bytes( 2 ) ).unwrap() ,
				)
			}
			_ => panic!( "no such statement: {label}" ) ,
		};
		let signer = SignKey::from_seed( &key( line , "secret" ) );
		assert_eq!( signer.public().as_bytes() , raw( line , "public" ) );
		assert_eq!( signer.sign( &statement ).as_slice() , signature , "{label}" );
		assert_eq!(
			signer.sign_bytes( &signed_bytes( label , &raw( line , "raw" ) ) ).as_slice() ,
			signature
		);
		assert_eq!( signer.public().check( &statement , &signature ) , Ok( () ) );
		labels.insert( label );
	}
	assert_eq!( labels.len() , 28 );
}

#[ test ]
fn a_changed_box_never_opens() {
	let pair = BoxKey::from_seed( &Key::random() );
	let ( collection , doc , doc_key ) = ( Uuid::random() , Uuid::random() , DocKey::random() );
	let sealed = seal_doc_key_for_account( &pair.public() , collection , doc , 2 , &doc_key );
	let label = "doc.key.account";
	let fields = |collection: Uuid , doc: Uuid , number: u64| {
		sealing::account_doc_key_fields( collection , doc , number )
	};
	let right = fields( collection , doc , 2 );
	assert_eq!( open_box( &pair , label , &right , &sealed ).unwrap() , doc_key.0.0 );
	assert_ne!( seal_doc_key_for_account( &pair.public() , collection , doc , 2 , &doc_key ) , sealed );

	// Every byte, with another bit each time.
	for index in 0..sealed.len() {
		let mut changed = sealed.clone();
		changed[ index ] ^= 1 << ( index % 8 );
		assert_eq!( open_box( &pair , label , &right , &changed ) , Err( CannotOpen ) , "byte {index}" );
	}
	for size in [ 0 , 1 , 1120 , 1121 , 1145 , 1160 , sealed.len() - 1 ] {
		assert_eq!(
			open_box( &pair , label , &right , &sealed[ ..size ] ) ,
			Err( CannotOpen ) ,
			"{size} bytes"
		);
	}
	for ( label , fields ) in [
		( "owner.key" , right.clone() ) ,
		( label , fields( doc , collection , 2 ) ) ,
		( label , fields( collection , doc , 1 ) ) ,
	] {
		assert_eq!( open_box( &pair , label , &fields , &sealed ) , Err( CannotOpen ) );
	}
	assert!( open_box( &BoxKey::from_seed( &Key::random() ) , label , &right , &sealed ).is_err() );
	for algorithm in 0..=255 {
		let mut changed = sealed.clone();
		changed[ 0 ] = algorithm;
		assert_eq!( open_box( &pair , label , &right , &changed ).is_ok() , algorithm == 2 );
		assert!( open( &doc_key.0 , label , &right , &changed ).is_err() );
	}
}

/// An X25519 half of zeros gives everyone the same secret. libsodium refuses it too.
#[ test ]
fn a_carrier_that_gives_a_known_secret_is_refused() {
	let pair = BoxKey::from_seed( &Key::random() );
	let ( mut carrier , secret ) = pair.public().share();
	assert!( pair.receive( &carrier ).unwrap() == secret );
	carrier[ CARRIER_SIZE - 32.. ].fill( 0 );
	assert_eq!( pair.receive( &carrier ) , Err( CannotOpen ) );
	assert_eq!( pair.receive( &carrier[ 1.. ] ) , Err( CannotOpen ) );
}

#[ test ]
fn a_signature_holds_for_one_thing_only() {
	let signer = SignKey::from_seed( &Key::random() );
	let public = signer.public();
	let ( instance , collection ) = ( Uuid::random() , Uuid::random() );
	let mode = |number , mode| Statement::collection_mode( instance , collection , number , mode );
	let right = mode( 1 , SignedMode::EndToEnd );
	let signature = signer.sign( &right );
	assert_eq!( public.check( &right , &signature ) , Ok( () ) );
	for index in 0..signature.len() {
		for bit in 0..8 {
			let mut changed = signature;
			changed[ index ] ^= 1 << bit;
			assert_eq!(
				public.check( &right , &changed ) ,
				Err( BadSignature ) ,
				"byte {index} bit {bit}"
			);
		}
		assert_eq!( public.check( &right , &signature[ ..index ] ) , Err( BadSignature ) );
	}
	for other in [
		mode( 2 , SignedMode::EndToEnd ) ,
		mode( 1 , SignedMode::HostReadable ) ,
		Statement::collection_mode( collection , instance , 1 , SignedMode::EndToEnd ) ,
	] {
		assert_eq!( public.check( &other , &signature ) , Err( BadSignature ) );
	}
	let other = SignKey::from_seed( &Key::random() ).public();
	assert_eq!( other.check( &right , &signature ) , Err( BadSignature ) );

	// The same text as another kind of thing.
	let list = signer.sign( &Statement::owner_list( "{}" ) );
	assert_eq!( public.check( &Statement::owner_list( "{}" ) , &list ) , Ok( () ) );
	assert_eq!( public.check( &Statement::account_public( "{}" ) , &list ) , Err( BadSignature ) );
	assert_eq!( public.check( &Statement::lambda_permit( "{}" ) , &list ) , Err( BadSignature ) );
}

/// Where one part of a change ends and the next begins is part of what is signed.
#[ test ]
fn the_parts_of_a_change_cannot_move() {
	let id = id( 1 );
	let of = |key: &[ u8 ] , body: &[ u8 ] , files_keys: &[ u8 ] , name: &str| {
		Statement::doc_change( &DocChange {
			instance: id ,
			collection: id ,
			doc: id ,
			account: id ,
			revision: 1 ,
			deleted: false ,
			action: id ,
			key_number: 1 ,
			key ,
			body ,
			files_keys ,
			id: name ,
		})
	};
	assert_eq!( of( b"ab" , b"cd" , b"ef" , "gh" ) , of( b"ab" , b"cd" , b"ef" , "gh" ) );
	assert_ne!( of( b"ab" , b"cd" , b"ef" , "gh" ) , of( b"a" , b"bcd" , b"ef" , "gh" ) );
	assert_ne!( of( b"ab" , b"cd" , b"ef" , "gh" ) , of( b"ab" , b"cde" , b"f" , "gh" ) );
	assert_ne!( of( b"ab" , b"cd" , b"ef" , "gh" ) , of( b"ab" , b"cd" , b"efg" , "h" ) );
}

#[ test ]
fn public_keys_are_checked() {
	let ( pair , signer ) = ( BoxKey::from_seed( &Key::random() ) , SignKey::from_seed( &Key::random() ) );
	assert_eq!( BoxPublicKey::read( pair.public().as_bytes() ) , Ok( pair.public() ) );
	assert_eq!( SignPublicKey::read( signer.public().as_bytes() ) , Ok( signer.public() ) );
	assert_eq!( pair.public().fingerprint().len() , 22 );
	for size in [ 0 , 31 , 33 , 1215 , 1217 ] {
		assert_eq!( BoxPublicKey::read( &vec![ 1; size ] ) , Err( NotPublicKey ) );
		assert_eq!( SignPublicKey::read( &vec![ 1; size ] ) , Err( NotPublicKey ) );
	}
	// Numbers that ML-KEM does not have, and a key that signs everything.
	assert_eq!( BoxPublicKey::read( &[ 0xff; BOX_PUBLIC_SIZE ] ) , Err( NotPublicKey ) );
	let mut weak = [ 0; 32 ];
	weak[ 0 ] = 1;
	assert_eq!( SignPublicKey::read( &weak ) , Err( NotPublicKey ) );
	for text in [ format!( "{pair:?}" ) , format!( "{signer:?}" ) ] {
		assert_eq!( text , "[key]" );
	}
}

/// These were made with libsodium in JavaScript.
#[ test ]
fn known_files() {
	let known = vectors();
	let ( line , parts ) = ( &known[ "files" ][ "box" ] , lines( &known[ "files" ] , "parts" ) );
	let ( pair , file ) = ( BoxKey::from_seed( &key( line , "secret" ) ) , uuid( &line[ "file" ] ) );
	assert_eq!( line[ "kind" ] , SealedKind::Nightly as u8 );
	let sealed = seal_box(
		&pair.public() ,
		&raw( line , "randomness" ).try_into().unwrap() ,
		raw( line , "nonce" ).try_into().unwrap() ,
		LABEL_FILE_BOX ,
		&box_fields( file , SealedKind::Nightly ) ,
		&raw( line , "key" ) ,
	);
	assert_eq!( sealed , raw( line , "sealed" ) );
	for part in parts {
		let fields = part_fields(
			file ,
			part[ "number" ].as_u64().unwrap() ,
			part[ "is_last" ].as_bool().unwrap() ,
		);
		let nonce = raw( part , "nonce" ).try_into().unwrap();
		let value = text( part , "value" ).as_bytes();
		assert_eq!(
			seal( &key( line , "key" ) , nonce , LABEL_FILE_PART , &fields , value ) ,
			raw( part , "sealed" )
		);
	}
	let line = &known[ "files" ][ "phrase" ];
	let ( file , salt ): ( _ , [ u8; 16 ] ) = ( uuid( &line[ "file" ] ) , raw( line , "salt" ).try_into().unwrap() );
	// The letters of this one are typed in another way than those that the answer was made with.
	let wrapping = phrase_key( text( line , "phrase" ) , &salt , PHRASE_COST );
	assert!( wrapping == key( line , "wrapping_key" ) );
	let fields = phrase_fields( file , SealedKind::Export , &salt , PHRASE_COST );
	let nonce = raw( line , "nonce" ).try_into().unwrap();
	let sealed_key = seal( &wrapping , nonce , LABEL_FILE_PHRASE , &fields , &raw( line , "key" ) );
	assert_eq!( sealed_key , raw( line , "sealed" ) );

	// A whole file of the first two, as one that restores it reads it.
	let start = [ &[ 1 , 1 ] , file.as_bytes() , &sealed ].concat();
	assert_eq!( start.len() , START_SIZE );
	let mut opener = FileOpener::new( &pair , SealedKind::Nightly , &start ).unwrap();
	assert_eq!( opener.file() , file );
	assert_eq!( opener.open( &raw( &parts[ 0 ] , "sealed" ) , false ).unwrap() , b"The first piece" );
	assert_eq!( opener.open( &raw( &parts[ 1 ] , "sealed" ) , true ).unwrap() , b"and the last" );
}

#[ test ]
fn a_file_opens_only_as_it_was_made() {
	let ( pair , file ) = ( BoxKey::random() , Uuid::random() );
	let ( mut sealer , start ) = FileSealer::new( &pair.public() , file , SealedKind::Repo );
	let ( one , two ) = ( sealer.seal( b"one" , false ) , sealer.seal( b"two" , true ) );
	assert_eq!( sealed_size( 6 ) + PART_GROWS as u64 , ( start.len() + one.len() + two.len() ) as u64 );
	assert_eq!( sealed_size( 0 ) , ( START_SIZE + PART_GROWS ) as u64 );
	let full = PART_SIZE as u64;
	assert_eq!( sealed_size( full + 1 ) - sealed_size( full ) , 1 + PART_GROWS as u64 );
	let open = || FileOpener::new( &pair , SealedKind::Repo , &start ).unwrap();
	assert_eq!( open().open( &one , false ).unwrap() , b"one" );
	// In another place, as the last although more follows, and as if something were left out.
	assert!( open().open( &two , true ).is_err() );
	assert!( open().open( &one , true ).is_err() );
	let mut opener = open();
	opener.open( &one , false ).unwrap();
	assert!( opener.open( &two , false ).is_err() );
	assert_eq!( opener.open( &two , true ).unwrap() , b"two" );
	assert!( FileOpener::new( &pair , SealedKind::Nightly , &start ).is_err() );
	assert!( FileOpener::new( &BoxKey::random() , SealedKind::Repo , &start ).is_err() );
	for at in [ 0 , 1 , 2 , 17 , 18 , 19 , START_SIZE - 1 ] {
		let mut other = start.clone();
		other[ at ] ^= 1;
		assert!( FileOpener::new( &pair , SealedKind::Repo , &other ).is_err() , "byte {at}" );
	}
	assert!( FileOpener::new( &pair , SealedKind::Repo , &start[ ..START_SIZE - 1 ] ).is_err() );

	let ( mut sum , mut sent ) = ( Sum::default() , SentSum::default() );
	for part in [ &b"ab"[ .. ] , b"" , b"c" ] {
		sum.add( part );
		sent.add( part );
	}
	assert_eq!( sum.end() , ( 3 , hash_piece( b"abc" ) ) );
	assert_eq!( sent.end() , ( 3 , "900150983cd24fb0d6963f7d28e17f72".to_owned() ) );
}

#[ test ]
fn a_passphrase_opens_only_its_own_file() {
	let file = Uuid::random();
	let ( mut sealer , start ) =
		FileSealer::with_passphrase( "one two three" , file , SealedKind::Export );
	assert_eq!( start.len() , PHRASE_START_SIZE );
	let part = sealer.seal( b"all of it" , true );
	let mut opener =
		FileOpener::with_passphrase( "one two three" , SealedKind::Export , &start ).unwrap();
	assert_eq!( opener.file() , file );
	assert_eq!( opener.open( &part , true ).unwrap() , b"all of it" );
	let opens = |phrase: &str , kind: SealedKind , start: &[ u8 ]| {
		FileOpener::with_passphrase( phrase , kind , start ).is_ok()
	};
	assert!( !opens( "one two four" , SealedKind::Export , &start ) );
	assert!( !opens( "one two three" , SealedKind::Repo , &start ) );
	assert!( !opens( "one two three" , SealedKind::Export , &start[ ..PHRASE_START_SIZE - 1 ] ) );
	// The kind of seal, the kind of file, the UUID, the salt, each number, and the key.
	for at in [ 0 , 1 , 2 , 17 , 18 , 33 , 34 , 37 , 41 , 45 , 46 , PHRASE_START_SIZE - 1 ] {
		let mut other = start.clone();
		other[ at ] ^= 1;
		assert!( !opens( "one two three" , SealedKind::Export , &other ) , "byte {at}" );
	}
}
