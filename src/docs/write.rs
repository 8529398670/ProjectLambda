use std::sync::Arc;

use anyhow::Result;
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use jiff::Timestamp;

use super::paths::{ Path , check_apart };
use super::{
     DEEPEST , Docs , MODE , Meta , check_id , collection , doc_key , doc_place , find , id_place , may ,
     no_doc , read_data , space ,
};
use crate::collections::Collection;
use crate::encryption::{ DocKey , Uuid , seal_body , wrap_doc_key };
use crate::json::{ Json , Object };
use crate::people::Instance;
use crate::store::{ DOC_IDS , DOC_META , WriteTx };
use crate::wire::{ Access , Call , Failure , Input , Reach };

/// The verbs that change one doc.
const CHANGES: [ &str; 5 ] =
     [ "docs.create" , "docs.set" , "docs.replace" , "docs.remove" , "docs.delete" ];

/// About what a doc takes besides its body, in bytes.
const AROUND: u64 = 1024;

/// One change that was asked for. All that can be checked without the database is
/// checked.
struct Change {
     collection: Arc<Collection> ,
     /// Only `docs.create` can be without one.
     id: Option<String> ,
     base: Option<u64> ,
     /// Whether to make the doc if there is none.
     create: bool ,
     what: What ,
}

enum What {
     Create( Object ) ,
     Set( Vec<( Path , Json )> ) ,
     Replace( Object ) ,
     Remove( Vec<Path> ) ,
     Delete ,
}

impl What {
     /// Makes the new `data` of a doc from the old.
     fn apply( self , mut data: Object ) -> Result<Object , Failure> {
          let wrong = |message: String| Failure::bad_input( "fields" , &message );
          match self {
               Self::Create( new ) | Self::Replace( new ) => return Ok( new ) ,
               Self::Set( fields ) => {
                    for ( path , value ) in fields {
                         path.set( &mut data , value ).map_err( wrong )?;
                    }
               }
               Self::Remove( paths ) => {
                    for path in paths {
                         path.remove( &mut data ).map_err( wrong )?;
                    }
               }
               Self::Delete => {}
          }
          Ok( data )
     }

     /// The key of the input that the data came from.
     fn field( &self ) -> &'static str {
          if matches!( self , Self::Create( _ ) | Self::Replace( _ ) ) { "data" } else { "fields" }
     }
}

/// What all changes of one call have in common.
struct Writer<'a> {
     docs: &'a Docs ,
     tx: &'a WriteTx ,
     instance: &'a Instance ,
     account: Uuid ,
     action: Uuid ,
     now: Timestamp ,
     /// How many bytes can still be written, once that was needed.
     room: Option<u64> ,
}

impl Docs {
     /// Runs one of the verbs that change one doc.
     pub( super ) fn write( &self , verb: &str , call: &Call , input: &Input ) -> Result<Json> {
          let reach = call.reach()?;
          let instance = self.instance( reach )?;
          let change = read_change( reach , &instance , verb , input )?;
          self.save( call , reach , &instance , |writer| writer.run( change ) )
     }

     /// Runs many changes, or none if one of them fails.
     pub( super ) fn batch( &self , call: &Call , input: &Input ) -> Result<Json> {
          let reach = call.reach()?;
          let instance = self.instance( reach )?;
          let sent = input.list( "changes" )?;
          let ( most , count ) = ( self.settings.limits.batch , sent.len() as u64 );
          if count > most {
               return Err( Failure::too_big( most , count ).into() );
          }
          // Reading them all first keeps other writers waiting less.
          let mut changes = Vec::new();
          for ( index , one ) in sent.iter().enumerate() {
               let read = read_entry( one )
                    .and_then( |( verb , input )| read_change( reach , &instance , verb , &input ) );
               changes.push( read.map_err( |failure| failure.with( "index" , index as u64 ) )? );
          }
          if changes.is_empty() {
               return Ok( Json::object( [ ( "results" , Json::List( Vec::new() ) ) ] ) );
          }
          self.save( call , reach , &instance , |writer| {
               let mut results = Vec::new();
               for ( index , change ) in changes.into_iter().enumerate() {
                    results.push( writer.run( change ).map_err( |error| at( error , index ) )? );
               }
               Ok( Json::object( [ ( "results" , Json::List( results ) ) ] ) )
          } )
     }

     fn save(
          &self ,
          call: &Call ,
          reach: &Reach ,
          instance: &Instance ,
          work: impl FnOnce( &mut Writer ) -> Result<Json> ,
     ) -> Result<Json> {
          instance.database.update( |tx| {
               // Whole seconds are always written with the same length, so they sort as
               // texts too.
               let now = Timestamp::from_second( Timestamp::now().as_second() )?;
               let ( account , action ) = ( reach.account , call.action_id );
               work( &mut Writer { docs: self , tx , instance , account , action , now , room: None } )
          } )
     }
}

/// Says which change of a batch an error is about.
fn at( error: anyhow::Error , index: usize ) -> anyhow::Error {
     match error.downcast::<Failure>() {
          Ok( failure ) => failure.with( "index" , index as u64 ).into() ,
          Err( error ) => error.context( format!( "change {index} of a batch" ) ) ,
     }
}

/// Reads one entry of a batch.
fn read_entry( entry: &Json ) -> Result<( &str , Input ) , Failure> {
     let wrong = |message: &str| Err( Failure::bad_input( "changes" , message ) );
     let Json::Object( entry ) = entry else { return wrong( "A change must be an object." ) };
     match ( entry.get( "verb" ) , entry.get( "input" ) ) {
          ( Some( Json::Text( verb ) ) , _ ) if !CHANGES.contains( &verb.as_str() ) => {
               wrong( "A batch cannot have that verb in it." )
          }
          ( Some( Json::Text( verb ) ) , Some( Json::Object( input ) ) ) => {
               Ok( ( verb , Input::from( input.clone() ) ) )
          }
          _ => wrong( "A change needs a verb and an input." ) ,
     }
}

fn read_change(
     reach: &Reach ,
     instance: &Instance ,
     verb: &str ,
     input: &Input ,
) -> Result<Change , Failure> {
     let wrong = |message: String| Failure::bad_input( "fields" , &message );
     let collection = collection( reach , instance , input , Access::Write )?;
     let what = match verb {
          "docs.create" => What::Create( input.object( "data" )?.clone() ) ,
          "docs.replace" => What::Replace( input.object( "data" )?.clone() ) ,
          "docs.set" => {
               let mut fields = Vec::new();
               for ( path , value ) in input.object( "fields" )? {
                    fields.push( ( Path::parse( path ).map_err( wrong )? , value.clone() ) );
               }
               check_apart( fields.iter().map( |( path , _ )| path ) ).map_err( wrong )?;
               What::Set( fields )
          }
          "docs.remove" => {
               let mut paths = Vec::new();
               for path in input.list( "fields" )? {
                    let Json::Text( path ) = path else {
                         return Err( wrong( "fields must be a list of texts.".to_owned() ) );
                    };
                    paths.push( Path::parse( path ).map_err( wrong )? );
               }
               check_apart( paths.iter() ).map_err( wrong )?;
               What::Remove( paths )
          }
          "docs.delete" => What::Delete ,
          other => unreachable!( "{other} does not change one doc" ) ,
     };
     let creates = matches!( what , What::Create( _ ) );
     let id = if creates { input.optional_text( "id" )? } else { Some( input.text( "id" )? ) };
     let id = id.map( |id| check_id( "id" , id ).map( str::to_owned ) ).transpose()?;
     let base = if creates { None } else { input.optional_number( "base_revision" )? };
     let create = match what {
          What::Create( _ ) => true ,
          What::Set( _ ) | What::Replace( _ ) => input.flag( "create" )? ,
          What::Remove( _ ) | What::Delete => false ,
     };
     Ok( Change { collection , id , base , create , what } )
}

impl Writer<'_> {
     /// Makes one change, and gives what its verb answers.
     fn run( &mut self , change: Change ) -> Result<Json> {
          let Change { collection , id , base , create , what } = change;
          let collection = collection.id;
          let found = match &id {
               Some( id ) => find( self.tx , self.instance , collection , id )? ,
               None => None ,
          };
          if matches!( what , What::Create( _ ) ) {
               if found.is_some() {
                    return Err( Failure::id_taken().into() );
               }
               return self.make( collection , id , what ).map( Json::object );
          }

          if found.as_ref().is_some_and( |( _ , meta )| !may( self.account , meta , Access::Write ) ) {
               return Err( no_doc().into() );
          }
          let revision = found.as_ref().map( |( _ , meta )| meta.revision );
          if base.is_some() && base != revision {
               return Err( Failure::changed( revision ).into() );
          }
          let shows_created = matches!( what , What::Set( _ ) | What::Replace( _ ) );
          let created = found.is_none();
          let done = match found {
               Some( ( doc , meta ) ) => self.change( collection , doc , meta , what )? ,
               None if create => self.make( collection , id , what )? ,
               None => return Err( no_doc().into() ) ,
          };
          let mut done = Object::from( done.map( |( name , value )| ( name.to_owned() , value ) ) );
          if shows_created {
               done.insert( "created".to_owned() , created.into() );
          }
          Ok( Json::Object( done ) )
     }

     fn make( &mut self , collection: Uuid , id: Option<String> , what: What ) -> Result<Done> {
          let doc = Uuid::random();
          let id = id.unwrap_or_else( || doc.to_string() );
          let body = self.body( what , Object::new() )?;
          let key = DocKey::random();
          let meta = Meta {
               id ,
               owner: self.account ,
               mode: MODE.to_owned() ,
               revision: 1 ,
               created_at: self.now ,
               changed_at: self.now ,
               action: self.action ,
               deleted: false ,
               key: URL_SAFE_NO_PAD.encode( wrap_doc_key( &self.instance.keys.doc_keys , doc , &key ) ) ,
          };
          self.tx.put( DOC_IDS , &id_place( self.instance , collection , &meta.id ) , &doc )?;
          self.put( collection , doc , &key , &meta , &body )
     }

     fn change( &mut self , collection: Uuid , doc: Uuid , mut meta: Meta , what: What ) -> Result<Done> {
          let old = if matches!( what , What::Replace( _ ) ) {
               Object::new()
          } else {
               read_data( self.tx , self.instance , collection , doc , &meta )?
          };
          // The body is sealed for its revision, so a deleted doc is sealed again too.
          let body = if matches!( what , What::Delete ) {
               meta.deleted = true;
               Json::Object( old ).to_string()
          } else {
               self.body( what , old )?
          };
          let key = doc_key( self.instance , doc , &meta )?;
          meta.revision += 1;
          meta.changed_at = self.now;
          meta.action = self.action;
          self.put( collection , doc , &key , &meta , &body )
     }

     /// Makes the new body of a doc, and checks that it may be saved.
     fn body( &mut self , what: What , old: Object ) -> Result<String> {
          let field = what.field();
          let data = Json::Object( what.apply( old )? );
          if is_deeper( &data , DEEPEST ) {
               let message = format!( "A doc can be nested {DEEPEST} deep at most." );
               return Err( Failure::bad_input( field , &message ).into() );
          }
          let body = data.to_string();
          let ( limit , size ) = ( self.docs.settings.limits.doc , body.len() as u64 );
          if size > limit {
               return Err( Failure::too_big( limit , size ).into() );
          }
          let room = match self.room {
               Some( room ) => room ,
               None => {
                    let used = space::used( &self.docs.settings.data_dir )?;
                    self.docs.settings.disk.saturating_sub( used )
               }
          };
          self.room = Some( room.checked_sub( size + AROUND ).ok_or_else( Failure::out_of_space )? );
          Ok( body )
     }

     fn put(
          &self ,
          collection: Uuid ,
          doc: Uuid ,
          key: &DocKey ,
          meta: &Meta ,
          body: &str ,
     ) -> Result<Done> {
          let place = doc_place( collection , doc );
          self.tx.put_body( &place , &seal_body( key , doc , meta.revision , body.as_bytes() ) )?;
          self.tx.put( DOC_META , &place , meta )?;
          Ok( [
               ( "id" , meta.id.as_str().into() ) ,
               ( "uuid" , doc.into() ) ,
               ( "revision" , meta.revision.into() ) ,
          ] )
     }
}

/// What every change answers with.
type Done = [ ( &'static str , Json ); 3 ];

/// Whether objects and lists are inside each other more than `most` times.
fn is_deeper( value: &Json , most: usize ) -> bool {
     let inside = |value: &Json| is_deeper( value , most - 1 );
     match value {
          Json::Object( object ) => most == 0 || object.values().any( inside ) ,
          Json::List( list ) => most == 0 || list.iter().any( inside ) ,
          _ => false ,
     }
}
