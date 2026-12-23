//! The host's databases. Every value in them is sealed for its own place, so a
//! copied file shows only bucket names and UUIDs.

use std::fs::{ DirBuilder , OpenOptions };
use std::io;
use std::ops::{ Bound , Deref };
use std::os::unix::fs::{ DirBuilderExt as _ , OpenOptionsExt as _ };
use std::path::{ Path , PathBuf };

use anyhow::{ Context as _ , Result , anyhow };
use redb::{
     DatabaseError , ReadTransaction , ReadableDatabase as _ , ReadableTable , TableDefinition ,
     WriteTransaction ,
};
use serde::Serialize;
use serde::de::DeserializeOwned;

use crate::encryption::{ HostKeys , InstanceKeys , RecordKey , Uuid , open_record , seal_record };

/// One group of records in a database.
#[ derive( Clone , Copy , Debug , PartialEq , Eq ) ]
pub struct Bucket( &'static str );

// The buckets of host.db.
pub const PEOPLE: Bucket = Bucket( "people" );
pub const ACCOUNTS: Bucket = Bucket( "accounts" );
pub const INSTANCES: Bucket = Bucket( "instances" );
pub const SESSIONS: Bucket = Bucket( "sessions" );
pub const LINKS: Bucket = Bucket( "links" );
pub const APPS: Bucket = Bucket( "apps" );
pub const PIECES: Bucket = Bucket( "pieces" );

// The buckets of an instance's database.
pub const COLLECTIONS: Bucket = Bucket( "collections" );
pub const DOC_META: Bucket = Bucket( "doc_meta" );
/// Holds bodies that are sealed with the key of their own doc.
pub const DOC_BODY: Bucket = Bucket( "doc_body" );
pub const DOC_IDS: Bucket = Bucket( "doc_ids" );

const HOST_BUCKETS: [ Bucket; 7 ] = [ PEOPLE , ACCOUNTS , INSTANCES , SESSIONS , LINKS , APPS , PIECES ];
const INSTANCE_BUCKETS: [ Bucket; 4 ] = [ COLLECTIONS , DOC_META , DOC_BODY , DOC_IDS ];

/// The host's own database in the data folder.
pub const HOST_FILE: &str = "host.db";

/// How much of a database is kept in memory, at most.
const CACHE: usize = 16 * 1024 * 1024;

impl Bucket {
     fn table( self ) -> TableDefinition<'static , &'static [ u8 ] , &'static [ u8 ]> {
          TableDefinition::new( self.0 )
     }
}

/// One open file. Only one process can have it open.
#[ derive( Debug ) ]
pub struct Database {
     file: redb::Database ,
     key: RecordKey ,
}

/// The folder of one instance.
#[ must_use ]
pub fn instance_dir( data_dir: &Path , id: Uuid ) -> PathBuf {
     data_dir.join( "instances" ).join( id.to_string() )
}

/// Makes a folder that only this user can enter, and those above it.
///
/// # Errors
///
/// If it cannot be made.
pub fn private_folder( path: &Path ) -> io::Result<()> {
     DirBuilder::new().recursive( true ).mode( 0o700 ).create( path )
}

impl Database {
     /// Opens the host's own database, and makes it if there is none.
     ///
     /// # Errors
     ///
     /// If another host has it open, or `secret.key` is not the one it was made
     /// with.
     pub fn open_host( data_dir: &Path , keys: &HostKeys ) -> Result<Self> {
          Self::open( &data_dir.join( HOST_FILE ) , &keys.records , &HOST_BUCKETS )
     }

     /// Opens the database of one instance, and makes it if there is none.
     ///
     /// # Errors
     ///
     /// As `open_host`.
     pub fn open_instance( data_dir: &Path , id: Uuid , keys: &InstanceKeys ) -> Result<Self> {
          let path = instance_dir( data_dir , id ).join( "instance.db" );
          Self::open( &path , &keys.records , &INSTANCE_BUCKETS )
     }

     fn open( path: &Path , key: &RecordKey , buckets: &[ Bucket ] ) -> Result<Self> {
          let open = || -> Result<Self> {
               private_folder( path.parent().context( "it has no folder" )? )?;
               // Made here first, so that only this user can read it.
               OpenOptions::new().append( true ).create( true ).mode( 0o600 ).open( path )?;
               let file = match redb::Builder::new().set_cache_size( CACHE ).create( path ) {
                    Err( DatabaseError::DatabaseAlreadyOpen ) => {
                         return Err( anyhow!( "another host is already using it" ) );
                    }
                    other => other? ,
               };
               let database = Self { file , key: key.clone() };
               let tx = database.file.begin_write()?;
               for bucket in buckets {
                    tx.open_table( bucket.table() )?;
               }
               tx.commit()?;
               database.check_key( buckets )?;
               Ok( database )
          };
          open().with_context( || path.display().to_string() )
     }

     /// Opens one record of each bucket, so that a wrong `secret.key` stops the
     /// start and not the first person who signs in.
     fn check_key( &self , buckets: &[ Bucket ] ) -> Result<()> {
          self.view( |tx| {
               for bucket in buckets.iter().filter( |bucket| **bucket != DOC_BODY ) {
                    for ( place , sealed ) in tx.sealed( *bucket , &[] , None , 1 )? {
                         open_record( &self.key , bucket.0 , &place , &sealed ).map_err( |_| {
                              anyhow!(
                                   "this secret.key does not open it. Put back the secret.key it was made with"
                              )
                         } )?;
                    }
               }
               Ok( () )
          } )
     }

     /// Reads. What it sees does not change while it runs.
     ///
     /// # Errors
     ///
     /// Those of `work`, and those of the disk.
     pub fn view<T>( &self , work: impl FnOnce( &Tx ) -> Result<T> ) -> Result<T> {
          work( &Tx { inner: Inner::Read( self.file.begin_read()? ) , key: self.key.clone() } )
     }

     /// Reads and writes. Only one runs at a time, so what it read is still true
     /// when it writes. An error undoes all of it.
     ///
     /// # Errors
     ///
     /// Those of `work`, and those of the disk.
     pub fn update<T>( &self , work: impl FnOnce( &WriteTx ) -> Result<T> ) -> Result<T> {
          let tx = WriteTx( Tx {
               inner: Inner::Write( self.file.begin_write()?.into() ) ,
               key: self.key.clone() ,
          } );
          let result = work( &tx )?;
          // Without the commit, dropping it undoes everything.
          if let Inner::Write( tx ) = tx.0.inner {
               tx.commit()?;
          }
          Ok( result )
     }
}

enum Inner {
     Read( ReadTransaction ) ,
     Write( Box<WriteTransaction> ) ,
}

/// One transaction. Everything it sees is from the same moment.
pub struct Tx {
     inner: Inner ,
     key: RecordKey ,
}

type Sealed = Vec<( Vec<u8> , Vec<u8> )>;

impl Tx {
     /// Reads a record, if there is one.
     ///
     /// # Errors
     ///
     /// If it does not open or is not such a record.
     pub fn get<T: DeserializeOwned>( &self , bucket: Bucket , place: &[ u8 ] ) -> Result<Option<T>> {
          self.raw( bucket , place )?.map( |sealed| self.read( bucket , place , &sealed ) ).transpose()
     }

     /// Reads the records whose place starts with `prefix` and comes after `after`,
     /// in order, and `most` of them at most.
     ///
     /// # Errors
     ///
     /// As `get`.
     pub fn list<T: DeserializeOwned>(
          &self ,
          bucket: Bucket ,
          prefix: &[ u8 ] ,
          after: Option<&[ u8 ]> ,
          most: usize ,
     ) -> Result<Vec<( Vec<u8> , T )>> {
          self.sealed( bucket , prefix , after , most )?
               .into_iter()
               .map( |( place , sealed )| {
                    let value = self.read( bucket , &place , &sealed )?;
                    Ok( ( place , value ) )
               } )
               .collect()
     }

     /// Reads every record of a bucket.
     ///
     /// # Errors
     ///
     /// As `get`.
     pub fn all<T: DeserializeOwned>( &self , bucket: Bucket ) -> Result<Vec<( Vec<u8> , T )>> {
          self.list( bucket , &[] , None , usize::MAX )
     }

     /// Reads a doc's body as it was sealed with the doc's own key, if there is
     /// one.
     ///
     /// # Errors
     ///
     /// Those of the disk.
     pub fn body( &self , place: &[ u8 ] ) -> Result<Option<Vec<u8>>> {
          self.raw( DOC_BODY , place )
     }

     fn read<T: DeserializeOwned>( &self , bucket: Bucket , place: &[ u8 ] , sealed: &[ u8 ] ) -> Result<T> {
          let read = || -> Result<T> {
               Ok( serde_json::from_slice( &open_record( &self.key , bucket.0 , place , sealed )? )? )
          };
          read().with_context( || format!( "a record in {}" , bucket.0 ) )
     }

     fn raw( &self , bucket: Bucket , place: &[ u8 ] ) -> Result<Option<Vec<u8>>> {
          // Each table has to live as long as what was found in it.
          match &self.inner {
               Inner::Read( tx ) => {
                    let table = tx.open_table( bucket.table() )?;
                    Ok( table.get( place )?.map( |value| value.value().to_vec() ) )
               }
               Inner::Write( tx ) => {
                    let table = tx.open_table( bucket.table() )?;
                    Ok( table.get( place )?.map( |value| value.value().to_vec() ) )
               }
          }
     }

     fn sealed(
          &self ,
          bucket: Bucket ,
          prefix: &[ u8 ] ,
          after: Option<&[ u8 ]> ,
          most: usize ,
     ) -> Result<Sealed> {
          match &self.inner {
               Inner::Read( tx ) => scan( &tx.open_table( bucket.table() )? , prefix , after , most ) ,
               Inner::Write( tx ) => scan( &tx.open_table( bucket.table() )? , prefix , after , most ) ,
          }
     }
}

fn scan(
     table: &impl ReadableTable<&'static [ u8 ] , &'static [ u8 ]> ,
     prefix: &[ u8 ] ,
     after: Option<&[ u8 ]> ,
     most: usize ,
) -> Result<Sealed> {
     let start = match after {
          Some( after ) if after >= prefix => Bound::Excluded( after ) ,
          _ => Bound::Included( prefix ) ,
     };
     let mut found = Vec::new();
     for entry in table.range( ( start , Bound::<&[ u8 ]>::Unbounded ) )? {
          let ( place , value ) = entry?;
          if found.len() == most || !place.value().starts_with( prefix ) {
               break;
          }
          found.push( ( place.value().to_vec() , value.value().to_vec() ) );
     }
     Ok( found )
}

/// A transaction that can also write. Everything done in it happens, or nothing.
pub struct WriteTx( Tx );

impl Deref for WriteTx {
     type Target = Tx;

     fn deref( &self ) -> &Tx {
          &self.0
     }
}

impl WriteTx {
     /// Writes a record.
     ///
     /// # Errors
     ///
     /// Those of the disk.
     pub fn put<T: Serialize>( &self , bucket: Bucket , place: &[ u8 ] , value: &T ) -> Result<()> {
          let sealed = seal_record( &self.key , bucket.0 , place , &serde_json::to_vec( value )? );
          self.put_raw( bucket , place , &sealed )
     }

     /// Writes a body that is already sealed with the doc's own key.
     ///
     /// # Errors
     ///
     /// Those of the disk.
     pub fn put_body( &self , place: &[ u8 ] , sealed: &[ u8 ] ) -> Result<()> {
          self.put_raw( DOC_BODY , place , sealed )
     }

     /// Removes a record or a body. It is no error if there is none.
     ///
     /// # Errors
     ///
     /// Those of the disk.
     pub fn delete( &self , bucket: Bucket , place: &[ u8 ] ) -> Result<()> {
          self.transaction()?.open_table( bucket.table() )?.remove( place )?;
          Ok( () )
     }

     fn put_raw( &self , bucket: Bucket , place: &[ u8 ] , sealed: &[ u8 ] ) -> Result<()> {
          self.transaction()?.open_table( bucket.table() )?.insert( place , sealed )?;
          Ok( () )
     }

     fn transaction( &self ) -> Result<&WriteTransaction> {
          match &self.0.inner {
               Inner::Write( tx ) => Ok( tx ) ,
               Inner::Read( _ ) => Err( anyhow!( "this transaction only reads" ) ) ,
          }
     }
}

#[ cfg( test ) ]
mod tests {
     use std::fs;
     use std::os::unix::fs::PermissionsExt as _;

     use serde::Deserialize;
     use tempfile::TempDir;

     use super::*;
     use crate::encryption::{
          CannotOpen , DocKey , Key , hash_doc_id , open_body , seal_body , wrap_doc_key ,
     };

     #[ derive( Serialize , Deserialize , Debug , PartialEq ) ]
     struct Record {
          name: String ,
     }

     fn record( name: &str ) -> Record {
          Record { name: name.to_owned() }
     }

     fn open() -> ( Database , TempDir , HostKeys ) {
          let ( dir , keys ) = ( TempDir::new().unwrap() , HostKeys::new( Key::random() ) );
          ( Database::open_host( dir.path() , &keys ).unwrap() , dir , keys )
     }

     fn get( database: &Database , bucket: Bucket , place: &[ u8 ] ) -> Result<Option<Record>> {
          database.view( |tx| tx.get( bucket , place ) )
     }

     #[ test ]
     fn records() {
          let ( database , dir , keys ) = open();
          database.update( |tx| tx.put( PEOPLE , b"a" , &record( "Sam" ) ) ).unwrap();
          drop( database );
          let database = Database::open_host( dir.path() , &keys ).unwrap();
          assert_eq!( get( &database , PEOPLE , b"a" ).unwrap() , Some( record( "Sam" ) ) );
          assert_eq!( get( &database , PEOPLE , b"b" ).unwrap() , None );
          database.update( |tx| tx.delete( PEOPLE , b"a" ) ).unwrap();
          assert_eq!( get( &database , PEOPLE , b"a" ).unwrap() , None );
     }

     #[ test ]
     fn an_error_undoes_everything() {
          let ( database , _dir , _ ) = open();
          let result: Result<()> = database.update( |tx| {
               tx.put( PEOPLE , b"a" , &record( "Sam" ) )?;
               tx.put( LINKS , b"b" , &record( "link" ) )?;
               assert!( tx.get::<Record>( PEOPLE , b"a" )?.is_some() );
               Err( anyhow!( "stop" ) )
          } );
          assert_eq!( result.unwrap_err().to_string() , "stop" );
          assert!( get( &database , PEOPLE , b"a" ).unwrap().is_none() );
          assert!( get( &database , LINKS , b"b" ).unwrap().is_none() );
     }

     #[ test ]
     fn lists() {
          let ( database , _dir , _ ) = open();
          database
               .update( |tx| {
                    for name in [ "b1" , "a3" , "a1" , "a2" ] {
                         tx.put( PEOPLE , name.as_bytes() , &record( name ) )?;
                    }
                    Ok( () )
               } )
               .unwrap();
          for ( prefix , after , most , want ) in [
               ( "" , None , 9 , vec![ "a1" , "a2" , "a3" , "b1" ] ) ,
               ( "a" , None , 9 , vec![ "a1" , "a2" , "a3" ] ) ,
               ( "a" , Some( "a1" ) , 9 , vec![ "a2" , "a3" ] ) ,
               ( "a" , Some( "a1" ) , 1 , vec![ "a2" ] ) ,
               ( "a" , Some( "a15" ) , 9 , vec![ "a2" , "a3" ] ) ,
               ( "a" , Some( "a3" ) , 9 , vec![] ) ,
               ( "b" , Some( "a1" ) , 9 , vec![ "b1" ] ) ,
               ( "c" , None , 9 , vec![] ) ,
          ] {
               let found: Vec<( Vec<u8> , Record )> = database
                    .view( |tx| tx.list( PEOPLE , prefix.as_bytes() , after.map( str::as_bytes ) , most ) )
                    .unwrap();
               for ( place , value ) in &found {
                    assert_eq!( place , value.name.as_bytes() );
               }
               let names: Vec<_> = found.iter().map( |( _ , value )| value.name.as_str() ).collect();
               assert_eq!( names , want , "{prefix} {after:?}" );
          }
     }

     #[ test ]
     fn a_wrong_key_stops_the_start() {
          let ( database , dir , _ ) = open();
          database.update( |tx| tx.put( SESSIONS , b"a" , &record( "Sam" ) ) ).unwrap();
          drop( database );
          let error = Database::open_host( dir.path() , &HostKeys::new( Key::random() ) ).unwrap_err();
          assert!( format!( "{error:#}" ).contains( "secret.key" ) , "{error:#}" );
     }

     #[ test ]
     fn a_second_host_is_refused() {
          let ( _database , dir , keys ) = open();
          let error = Database::open_host( dir.path() , &keys ).unwrap_err();
          assert!( format!( "{error:#}" ).contains( "another host" ) , "{error:#}" );
     }

     /// A record copied to another place inside the file must not open there.
     #[ test ]
     fn a_moved_record_does_not_open() {
          let ( database , _dir , _ ) = open();
          database.update( |tx| tx.put( PEOPLE , b"a" , &record( "Sam" ) ) ).unwrap();
          database
               .update( |tx| {
                    let sealed = tx.raw( PEOPLE , b"a" )?.unwrap();
                    tx.put_raw( PEOPLE , b"b" , &sealed )?;
                    tx.put_raw( ACCOUNTS , b"a" , &sealed )
               } )
               .unwrap();
          for ( bucket , place ) in [ ( PEOPLE , b"b" ) , ( ACCOUNTS , b"a" ) ] {
               let error = get( &database , bucket , place ).unwrap_err();
               assert_eq!( error.downcast_ref() , Some( &CannotOpen ) );
          }
     }

     /// What a copy of the disk shows. The marker goes through every way of
     /// writing.
     #[ test ]
     fn the_files_show_no_text() {
          const MARKER: &str = "markertext";
          let ( host , dir , keys ) = open();
          let [ instance , collection , doc ] = [ Uuid::random() , Uuid::random() , Uuid::random() ];
          let instance_keys = keys.instance( instance );
          let database = Database::open_instance( dir.path() , instance , &instance_keys ).unwrap();
          host.update( |tx| tx.put( PEOPLE , doc.as_bytes() , &record( MARKER ) ) ).unwrap();

          let key = DocKey::random();
          let place = [ collection.as_bytes() , doc.as_bytes() ].concat();
          let hidden = hash_doc_id( &instance_keys.doc_ids , MARKER );
          let index = [ collection.as_bytes() , hidden.as_slice() ].concat();
          let body = MARKER.repeat( 100 );
          database
               .update( |tx| {
                    tx.put_body( &place , &seal_body( &key , doc , 1 , body.as_bytes() ) )?;
                    let wrapped = wrap_doc_key( &instance_keys.doc_keys , doc , &key );
                    tx.put( DOC_META , &place , &( MARKER , wrapped ) )?;
                    tx.put( DOC_IDS , &index , &doc )
               } )
               .unwrap();
          database
               .view( |tx| {
                    assert_eq!( tx.get( DOC_IDS , &index )? , Some( doc ) );
                    let opened = open_body( &key , doc , 1 , &tx.body( &place )?.unwrap() )?;
                    assert_eq!( opened , body.as_bytes() );
                    assert!( tx.body( b"none" )?.is_none() );
                    Ok( () )
               } )
               .unwrap();
          drop( ( host , database ) );

          let folder = instance_dir( dir.path() , instance );
          assert_eq!( fs::metadata( &folder ).unwrap().permissions().mode() & 0o077 , 0 );
          for ( path , bucket ) in
               [ ( dir.path().join( HOST_FILE ) , "people" ) , ( folder.join( "instance.db" ) , "doc_meta" ) ]
          {
               assert_eq!( fs::metadata( &path ).unwrap().permissions().mode() & 0o777 , 0o600 );
               let raw = fs::read( &path ).unwrap();
               let has = |text: &str| raw.windows( text.len() ).any( |part| part == text.as_bytes() );
               assert!( has( bucket ) && !has( MARKER ) , "{}" , path.display() );
          }
     }
}
