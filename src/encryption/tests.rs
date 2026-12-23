use std::collections::HashSet;
use std::path::Path;

use super::sealing::{ LABEL_DOC_BODY , LABEL_DOC_KEY , LABEL_RECORD , body_fields , open , seal };
use super::subkeys::instance_root;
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
               for name in [ "chacha20poly1305" , "blake2" , "getrandom" , "subtle" , "rand" , "sha2" ] {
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
     let ( session , page ) = ( Uuid::random() , Uuid::random() );
     let secret = page_file_secret( &keys , session , page );
     assert_eq!( read_page_file_secret( &keys , &secret ) , Some( ( session , page ) ) );
     assert_eq!( page_file_secret( &keys , session , page ) , secret );
     let swapped = page_file_secret( &keys , page , session );
     assert_eq!( read_page_file_secret( &keys , &swapped ) , Some( ( page , session ) ) );
     let mixed = format!( "{}{}" , &swapped[ ..42 ] , &secret[ 42.. ] );
     for bad in [ "" , "a" , &secret[ ..85 ] , &mixed , &format!( "{secret}=" ) ] {
          assert_eq!( read_page_file_secret( &keys , bad ) , None , "{bad}" );
     }
     let other = HostKeys::new( Key::random() ).page_files;
     assert_eq!( read_page_file_secret( &other , &secret ) , None );
}
