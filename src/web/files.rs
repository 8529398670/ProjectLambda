use std::collections::HashMap;
use std::io::Write as _;

use anyhow::{ Context as _ , Result };
use bytes::Bytes;
use flate2::Compression;
use flate2::write::GzEncoder;
use http_body_util::Full;
use hyper::header::{
     ACCEPT_ENCODING , CONTENT_ENCODING , CONTENT_TYPE , ETAG , HeaderName , HeaderValue , IF_NONE_MATCH ,
     VARY ,
};
use hyper::{ HeaderMap , StatusCode };

use super::Response;
use super::headers::{ HOST_PREFIX , SHELL_PREFIX };
use crate::encryption::{ Uuid , file_tag };
use crate::json::Json;
use crate::language;
use crate::pieces::Pieces;

/// The files that come with the host: `shell/`, `lib/` and `config/language.yaml`.
/// `build.rs` puts them here.
pub const OWN_FILES: &[ ( &str , &[ u8 ] ) ] = include!( concat!( env!( "OUT_DIR" ) , "/own_files.rs" ) );

/// The host's own stylesheet, which every page can load.
const STYLES: &str = "lib/host.css";

/// Those files and the ones of every page, ready to send.
#[ derive( Debug ) ]
pub struct Files {
     shell_page: File ,
     /// The rest of the host's own, by address.
     others: HashMap<String , File> ,
     /// By the page, and then by the path in its folder.
     pages: HashMap<Uuid , HashMap<String , File>> ,
}

#[ derive( Debug ) ]
struct File {
     kind: &'static str ,
     /// A weak tag, because the compressed file has it too.
     tag: HeaderValue ,
     body: Bytes ,
     /// The same compressed, unless that is no smaller.
     packed: Option<Bytes> ,
}

impl Files {
     /// Reads and compresses everything once.
     ///
     /// # Errors
     ///
     /// If the shell's page is missing or its texts cannot be read.
     pub fn read( source: &[ ( &str , &[ u8 ] ) ] ) -> Result<Self> {
          let mut shell_page = None;
          let mut others = HashMap::new();
          for &( name , body ) in source {
               if name == "shell/index.html" {
                    shell_page = Some( File::new( name , copy( body ) )? );
               } else if name == "config/language.yaml" {
                    let texts = language::read( str::from_utf8( body )? ).context( name.to_owned() )?;
                    let name = "language.json";
                    let file = File::new( name , Json::Object( texts ).to_string().into() )?;
                    others.insert( format!( "{SHELL_PREFIX}{name}" ) , file );
               } else if name == STYLES {
                    let whole = join_styles( source , str::from_utf8( body )? )?;
                    others.insert( format!( "{HOST_PREFIX}{name}" ) , File::new( name , whole.into() )? );
               } else {
                    others.insert( format!( "{HOST_PREFIX}{name}" ) , File::new( name , copy( body ) )? );
               }
          }
          let shell_page = shell_page.context( "shell/index.html is missing" )?;
          Ok( Self { shell_page , others , pages: HashMap::new() } )
     }

     /// Adds the files of every page. They are what was read at the start, so an
     /// address can only ever name one of those and never reaches the disk.
     ///
     /// # Errors
     ///
     /// If one cannot be compressed.
     pub fn add_pages( &mut self , pieces: &Pieces ) -> Result<()> {
          for piece in pieces.iter() {
               let mut files = HashMap::new();
               for ( name , body ) in &piece.files {
                    files.insert( name.clone() , File::new( name , body.clone() )? );
               }
               self.pages.insert( piece.id , files );
          }
          Ok( () )
     }

     /// Answers with the shell's one HTML file.
     pub( super ) fn shell_page( &self , asked: &HeaderMap ) -> Response {
          self.shell_page.send( asked )
     }

     /// Answers with one file of the shell or of the library for pages, if there is
     /// one at the address.
     pub( super ) fn own( &self , path: &str , asked: &HeaderMap ) -> Option<Response> {
          Some( self.others.get( path )?.answer( asked ) )
     }

     /// Answers with one file of a page. `path` is what the address has after the
     /// secret.
     pub( super ) fn of_page( &self , page: Uuid , path: &str , asked: &HeaderMap ) -> Option<Response> {
          Some( self.pages.get( &page )?.get( &decode( path )? )?.answer( asked ) )
     }
}

/// Puts the stylesheets that the host's own one imports in their places. A browser
/// would find out about them only once it has read the first, and ask for them then.
fn join_styles( source: &[ ( &str , &[ u8 ] ) ] , styles: &str ) -> Result<String> {
     let mut whole = String::new();
     for line in styles.lines() {
          let import =
               line.strip_prefix( "@import url(\"" ).and_then( |rest| rest.strip_suffix( "\");" ) );
          if let Some( path ) = import {
               let name = format!( "lib/{path}" );
               let ( _ , body ) = source
                    .iter()
                    .find( |( other , _ )| *other == name )
                    .with_context( || format!( "{name} is missing" ) )?;
               // Addresses in it start from its own folder.
               let folder = path.rsplit_once( '/' ).map_or( "" , |( folder , _ )| folder );
               let fonts = format!( "url(\"{folder}/fonts/" );
               whole.push_str( &str::from_utf8( body )?.replace( "url(\"fonts/" , &fonts ) );
          } else {
               whole.push_str( line );
          }
          whole.push( '\n' );
     }
     Ok( whole )
}

fn copy( body: &[ u8 ] ) -> Bytes {
     Bytes::copy_from_slice( body )
}

/// Turns the `%20` and the like of an address back into what they stand for. There is
/// nothing if one is broken or the result is not UTF-8.
fn decode( path: &str ) -> Option<String> {
     let mut parts = path.split( '%' );
     let mut raw = parts.next()?.as_bytes().to_vec();
     for part in parts {
          let digits =
               part.get( ..2 ).filter( |two| two.bytes().all( |one| one.is_ascii_hexdigit() ) )?;
          raw.push( u8::from_str_radix( digits , 16 ).ok()? );
          raw.extend( &part.as_bytes()[ 2.. ] );
     }
     String::from_utf8( raw ).ok()
}

impl File {
     /// Sends the file, or says that the browser has it already.
     fn answer( &self , asked: &HeaderMap ) -> Response {
          let known = list( asked , &IF_NONE_MATCH ).any( |tag| tag.as_bytes() == self.tag.as_bytes() );
          let mut response = if known {
               let mut unchanged = Response::default();
               *unchanged.status_mut() = StatusCode::NOT_MODIFIED;
               unchanged
          } else {
               self.send( asked )
          };
          response.headers_mut().insert( ETAG , self.tag.clone() );
          response
     }

     fn new( name: &str , body: Bytes ) -> Result<Self> {
          let kind = kind_of( name );
          let mut packed = Vec::new();
          if is_text( kind ) {
               let mut packer = GzEncoder::new( packed , Compression::best() );
               packer.write_all( &body )?;
               packed = packer.finish()?;
          }
          let smaller = !packed.is_empty() && packed.len() < body.len() / 10 * 9;
          Ok( Self {
               kind ,
               tag: HeaderValue::from_str( &format!( "W/\"{}\"" , file_tag( &body ) ) )? ,
               body ,
               packed: smaller.then( || packed.into() ) ,
          } )
     }

     fn send( &self , asked: &HeaderMap ) -> Response {
          let packed = self.packed.as_ref().filter( |_| takes_gzip( asked ) );
          let mut response = Response::new( Full::new( packed.unwrap_or( &self.body ).clone() ) );
          let headers = response.headers_mut();
          headers.insert( CONTENT_TYPE , HeaderValue::from_static( self.kind ) );
          if self.packed.is_some() {
               headers.insert( VARY , HeaderValue::from_static( "Accept-Encoding" ) );
          }
          if packed.is_some() {
               headers.insert( CONTENT_ENCODING , HeaderValue::from_static( "gzip" ) );
          }
          response
     }
}

fn kind_of( name: &str ) -> &'static str {
     let ending = name.rsplit_once( '.' ).map_or( "" , |( _ , ending )| ending ).to_ascii_lowercase();
     match ending.as_str() {
          "html" => "text/html; charset=utf-8" ,
          "js" | "mjs" => "text/javascript; charset=utf-8" ,
          "css" => "text/css; charset=utf-8" ,
          "txt" | "md" | "yaml" => "text/plain; charset=utf-8" ,
          "json" | "map" => "application/json" ,
          "svg" => "image/svg+xml" ,
          "png" => "image/png" ,
          "jpg" | "jpeg" => "image/jpeg" ,
          "gif" => "image/gif" ,
          "webp" => "image/webp" ,
          "avif" => "image/avif" ,
          "ico" => "image/x-icon" ,
          "woff" => "font/woff" ,
          "woff2" => "font/woff2" ,
          "ttf" => "font/ttf" ,
          "mp3" => "audio/mpeg" ,
          "m4a" => "audio/mp4" ,
          "ogg" => "audio/ogg" ,
          "wav" => "audio/wav" ,
          "mp4" => "video/mp4" ,
          "webm" => "video/webm" ,
          "wasm" => "application/wasm" ,
          "pdf" => "application/pdf" ,
          _ => "application/octet-stream" ,
     }
}

/// Whether files of a kind get much smaller. Pictures and sounds are compressed
/// already.
fn is_text( kind: &str ) -> bool {
     kind.starts_with( "text/" )
          || matches!( kind , "application/json" | "image/svg+xml" | "application/wasm" | "font/ttf" )
}

/// The parts of a header that is a list, from every line of it.
fn list<'a>( headers: &'a HeaderMap , name: &HeaderName ) -> impl Iterator<Item = &'a str> {
     let lines = headers.get_all( name ).into_iter().filter_map( |value| value.to_str().ok() );
     lines.flat_map( |line| line.split( ',' ) ).map( str::trim )
}

fn takes_gzip( asked: &HeaderMap ) -> bool {
     list( asked , &ACCEPT_ENCODING ).any( |part| {
          let ( name , weight ) = part.split_once( ';' ).unwrap_or( ( part , "q=1" ) );
          let weight = weight.trim().strip_prefix( "q=" ).and_then( |weight| weight.parse().ok() );
          name.trim().eq_ignore_ascii_case( "gzip" ) && weight.is_none_or( |weight: f32| weight > 0.0 )
     } )
}
