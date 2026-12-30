//! What one request gets.

use std::collections::HashMap;
use std::io::{ self , SeekFrom , Write as _ };
use std::ops::Range;
use std::path::Path;
use std::sync::Arc;
use std::time::{ Duration , Instant };

use bytes::Bytes;
use flate2::Compression;
use flate2::write::GzEncoder;
use http_body_util::combinators::BoxBody;
use http_body_util::{ BodyExt as _ , Full , StreamBody };
use hyper::body::Frame;
use hyper::header::{
	ACCEPT_ENCODING , ACCEPT_RANGES , ALLOW , CACHE_CONTROL , CONTENT_DISPOSITION , CONTENT_ENCODING ,
	CONTENT_LENGTH , CONTENT_RANGE , CONTENT_SECURITY_POLICY , CONTENT_TYPE , ETAG , HeaderMap ,
	HeaderName , HeaderValue , IF_NONE_MATCH , IF_RANGE , LOCATION , RANGE , REFERRER_POLICY , VARY ,
	X_CONTENT_TYPE_OPTIONS ,
};
use hyper::http::response::Builder;
use hyper::{ Method , Response , StatusCode };
use tokio::fs::File as OpenFile;
use tokio::io::{ AsyncReadExt as _ , AsyncSeekExt as _ };
use tokio::sync::{ Notify , mpsc };
use tokio::time::{ sleep , timeout };

use crate::limits::{ Open , Pace };
use crate::list::{ File , Found , Site , Sites };

pub type Body = BoxBody<Bytes , io::Error>;

/// Where the host looks whether an address leads here.
const PROBE: &str = "/.well-known/projectlambda";
const PLAIN: &str = "text/plain; charset=utf-8";
/// What is read of a file at once.
const AT_ONCE: usize = 64 * 1024;
/// How long a visitor can take for a piece of that size.
pub const SLOWEST: Duration = Duration::from_secs( 30 );
const ROBOTS: HeaderName = HeaderName::from_static( "x-robots-tag" );

/// One part of an answer: a file, and from where to where.
type Slice = ( Arc<Path> , Range<u64> );

/// What sends the bytes of an answer.
pub struct Sender {
	pub sites: Arc<Sites> ,
	pub pace: Arc<Pace> ,
	/// Told if the visitor takes nothing any more. Then the connection has to end.
	pub stuck: Arc<Notify> ,
	/// Counts this answer for the visitor.
	pub open: Arc<Open> ,
}

/// How an answer says what it has.
struct Shown<'a> {
	status: StatusCode ,
	site: &'a Site ,
	file: &'a File ,
	/// For a page that is not there, nothing of it is asked for in pieces or kept.
	is_missing: bool ,
}

pub fn plain( status: StatusCode , text: &'static str ) -> Response<Body> {
	common( status )
		.header( CONTENT_TYPE , PLAIN )
		.body( full( Bytes::from_static( text.as_bytes() ) ) )
		.expect( "these headers are good" )
}

fn full( bytes: Bytes ) -> Body {
	Full::new( bytes ).map_err( |never| match never {} ).boxed()
}

fn common( status: StatusCode ) -> Builder {
	Response::builder()
		.status( status )
		.header( CACHE_CONTROL , "no-cache, no-transform" )
		.header( X_CONTENT_TYPE_OPTIONS , "nosniff" )
		.header( REFERRER_POLICY , "strict-origin-when-cross-origin" )
}

fn text<'a>( headers: &'a HeaderMap , name: &HeaderName ) -> &'a str {
	headers.get( name ).and_then( |value| value.to_str().ok() ).unwrap_or_default()
}

/// Whether the visitor takes gzip.
fn takes_gzip( headers: &HeaderMap ) -> bool {
	text( headers , &ACCEPT_ENCODING ).split( ',' ).any( |one| {
		let ( name , weight ) = one.split_once( ';' ).unwrap_or( ( one , "" ) );
		let is_refused = weight.trim().strip_prefix( "q=" ).is_some_and( |weight| {
			weight.trim().parse::<f32>().is_ok_and( |weight| weight <= 0.0 )
		});
		name.trim().eq_ignore_ascii_case( "gzip" ) && !is_refused
	})
}

/// Whether a browser has it already.
fn is_known( headers: &HeaderMap , tag: &str ) -> bool {
	text( headers , &IF_NONE_MATCH ).split( ',' ).any( |one| {
		let one = one.trim();
		let one = one.strip_prefix( "W/" ).unwrap_or( one ).trim_matches( '"' );
		one == "*" || one == tag || one.strip_suffix( "-gz" ) == Some( tag )
	})
}

/// Reads which bytes are asked for. More than one range is answered with all of it.
fn range( headers: &HeaderMap , size: u64 , tag: &str ) -> Option<Result<Range<u64> , ()>> {
	let asked = text( headers , &RANGE ).strip_prefix( "bytes=" )?;
	let only_if = text( headers , &IF_RANGE );
	if asked.contains( ',' ) || ( !only_if.is_empty() && only_if.trim_matches( '"' ) != tag ) {
		return None;
	}
	let ( from , to ) = asked.trim().split_once( '-' )?;
	let range = if from.is_empty() {
		let last: u64 = to.parse().ok()?;
		size.saturating_sub( last )..size
	} else {
		let end = if to.is_empty() { size } else { to.parse::<u64>().ok()?.saturating_add( 1 ) };
		from.parse().ok()?..end.min( size )
	};
	Some( if range.start < range.end { Ok( range ) } else { Err( () ) } )
}

pub fn answer(
	site: &Site ,
	method: &Method ,
	path: &str ,
	headers: &HeaderMap ,
	sender: Sender ,
) -> Response<Body> {
	if method != Method::GET && method != Method::HEAD {
		let mut refused =
			plain( StatusCode::METHOD_NOT_ALLOWED , "This site only has pages to read.\n" );
		refused.headers_mut().insert( ALLOW , HeaderValue::from_static( "GET, HEAD" ) );
		return refused;
	}
	if path == PROBE
		&& let Some( probe ) = &site.probe
	{
		let answer = common( StatusCode::OK ).header( CONTENT_TYPE , PLAIN );
		return answer.body( full( Bytes::from( probe.clone() ) ) ).expect( "these headers are good" );
	}
	let shown = match site.find( path ) {
		Found::To( to ) => {
			let moved = common( StatusCode::MOVED_PERMANENTLY ).header( LOCATION , to );
			return moved.body( full( Bytes::new() ) ).expect( "the list was checked" );
		}
		Found::Missing( None ) => return plain( StatusCode::NOT_FOUND , "There is nothing here.\n" ) ,
		Found::Missing( Some( file ) ) => {
			Shown { status: StatusCode::NOT_FOUND , site , file , is_missing: true }
		}
		Found::File( file ) => Shown { status: StatusCode::OK , site , file , is_missing: false } ,
	};
	shown.answer( method , headers , sender )
}

impl Shown<'_> {
	fn answer( &self , method: &Method , headers: &HeaderMap , sender: Sender ) -> Response<Body> {
		let ( file , tag ) = ( self.file , &self.file.tag );
		if !self.is_missing && is_known( headers , tag ) {
			let same = self.start( StatusCode::NOT_MODIFIED ).header( ETAG , format!( "\"{tag}\"" ) );
			return same.body( full( Bytes::new() ) ).expect( "the list was checked" );
		}
		let has_marks = !file.marks.is_empty();
		let wants_part = !self.is_missing && !has_marks && headers.contains_key( RANGE );
		let is_gzip = ( has_marks || file.zipped.is_some() ) && !wants_part && takes_gzip( headers );
		let mut answer = self.start( self.status ).header( CONTENT_TYPE , &file.kind );
		if has_marks || file.zipped.is_some() {
			answer = answer.header( VARY , "accept-encoding" );
		}
		if !self.is_missing {
			let end = if is_gzip { "-gz" } else { "" };
			answer = answer.header( ETAG , format!( "\"{tag}{end}\"" ) );
		}
		if file.download {
			answer = answer.header( CONTENT_DISPOSITION , "attachment" );
		}
		let mut slices = self.slices( &sender.sites );
		let mut length = Some( slices.iter().map( |( _ , range )| range.end - range.start ).sum() );
		if is_gzip {
			answer = answer.header( CONTENT_ENCODING , "gzip" );
			// The one with parts is made as it goes, so nobody knows how long it gets.
			length = file.zipped.filter( |_| !has_marks );
			if let Some( size ) = length {
				slices = vec![ ( sender.sites.path_of( &file.file , true ).into() , 0..size ) ];
			}
		} else if !has_marks && !self.is_missing {
			answer = answer.header( ACCEPT_RANGES , "bytes" );
			match range( headers , file.size , tag ) {
				None => {}
				Some( Err( () ) ) => {
					let mut refused = plain(
						StatusCode::RANGE_NOT_SATISFIABLE ,
						"There is no such part of it.\n" ,
					);
					let size = HeaderValue::from_str( &format!( "bytes */{}" , file.size ) );
					refused.headers_mut().insert( CONTENT_RANGE , size.expect( "it is a number" ) );
					return refused;
				}
				Some( Ok( range ) ) => {
					let said =
						format!( "bytes {}-{}/{}" , range.start , range.end - 1 , file.size );
					answer = answer
						.status( StatusCode::PARTIAL_CONTENT )
						.header( CONTENT_RANGE , said );
					length = Some( range.end - range.start );
					slices[ 0 ].1 = range;
				}
			}
		}
		if let Some( length ) = length {
			answer = answer.header( CONTENT_LENGTH , length );
		}
		let body = if method == Method::HEAD {
			full( Bytes::new() )
		} else {
			let ( to , from ) = mpsc::channel( 1 );
			let body = Received( from , Arc::clone( &sender.open ) );
			tokio::spawn( send( slices , is_gzip && has_marks , sender , to ) );
			StreamBody::new( body ).boxed()
		};
		answer.body( body ).expect( "the list was checked" )
	}

	/// What every answer with this file has.
	fn start( &self , status: StatusCode ) -> Builder {
		let start = common( status ).header( CONTENT_SECURITY_POLICY , &self.site.policy );
		if self.file.unlisted { start.header( ROBOTS , "noindex" ) } else { start }
	}

	/// The file, with the parts in place of their marks.
	fn slices( &self , sites: &Sites ) -> Vec<Slice> {
		let ( file , mut at , mut slices ) = ( self.file , 0 , Vec::new() );
		let own: Arc<Path> = sites.path_of( &file.file , false ).into();
		let mut parts = HashMap::<_ , Arc<Path>>::new();
		for ( from , to , part ) in &file.marks {
			slices.push( ( own.clone() , at..*from ) );
			let part = &self.site.parts[ part ];
			let path = parts.entry( &part.file );
			let path = path.or_insert_with( || sites.path_of( &part.file , false ).into() );
			slices.push( ( Arc::clone( path ) , 0..part.size ) );
			at = *to;
		}
		slices.push( ( own , at..file.size ) );
		slices
	}
}

/// What a task sends, as the frames of an answer.
struct Received( mpsc::Receiver<io::Result<Bytes>> , #[ expect( dead_code ) ] Arc<Open> );

impl futures_core::Stream for Received {
	type Item = io::Result<Frame<Bytes>>;

	fn poll_next(
		mut self: std::pin::Pin<&mut Self> ,
		context: &mut std::task::Context<'_> ,
	) -> std::task::Poll<Option<Self::Item>> {
		self.0.poll_recv( context ).map( |got| got.map( |bytes| bytes.map( Frame::data ) ) )
	}
}

/// Reads one after the other and hands it on, as fast as all visitors together may go.
async fn send(
	slices: Vec<Slice> ,
	is_gzip: bool ,
	sender: Sender ,
	to: mpsc::Sender<io::Result<Bytes>> ,
) {
	let mut zip = is_gzip.then( || GzEncoder::new( Vec::new() , Compression::new( 5 ) ) );
	let sent = async {
		let mut last: Option<( Arc<Path> , OpenFile )> = None;
		for ( path , range ) in slices {
			let ( mut at , end ) = ( range.start , range.end );
			if at == end {
				continue;
			}
			if last.as_ref().is_none_or( |( open , _ )| *open != path ) {
				last = Some( ( Arc::clone( &path ) , OpenFile::open( &path ).await? ) );
			}
			let ( _ , file ) = last.as_mut().expect( "it was just opened" );
			file.seek( SeekFrom::Start( at ) ).await?;
			while at < end {
				let size = usize::try_from( end - at ).unwrap_or( AT_ONCE ).min( AT_ONCE );
				let mut piece = vec![ 0; size ];
				file.read_exact( &mut piece ).await?;
				at += size as u64;
				let piece = match &mut zip {
					None => piece ,
					Some( zip ) => {
						zip.write_all( &piece )?;
						std::mem::take( zip.get_mut() )
					}
				};
				if !hand_on( piece , &sender , &to ).await {
					return Ok( () );
				}
			}
		}
		if let Some( zip ) = zip.take() {
			hand_on( zip.finish()? , &sender , &to ).await;
		}
		io::Result::Ok( () )
	};
	if let Err( error ) = sent.await {
		eprintln!( "[sites] a file could not be read: {error}" );
		// The visitor has to see that this is not all of it.
		let _ = to.send( Err( error ) ).await;
	}
}

/// Gives whether the visitor is still there.
async fn hand_on( piece: Vec<u8> , sender: &Sender , to: &mpsc::Sender<io::Result<Bytes>> ) -> bool {
	if piece.is_empty() {
		return true;
	}
	sleep( sender.pace.take( piece.len() , Instant::now() ) ).await;
	match timeout( SLOWEST , to.send( Ok( Bytes::from( piece ) ) ) ).await {
		Ok( sent ) => sent.is_ok() ,
		Err( _ ) => {
			sender.stuck.notify_one();
			false
		}
	}
}
