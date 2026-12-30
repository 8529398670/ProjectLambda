//! What Claude talks to: the Model Context Protocol, in which an app is a list of tools. A tool is
//! nothing of its own. It becomes ordinary requests with the key of the connector, so that rights,
//! limits and the history are the same as everywhere.
//!
//! Two ways of the protocol are spoken: the one of 2026, where each request stands alone, and that
//! of 2025, which begins with `initialize`. No session is kept in either.

mod asking;
mod everything;
mod tools;

use std::fmt;
use std::sync::{ Arc , Mutex , PoisonError };

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use tokio::sync::Semaphore;
use tokio::task::spawn_blocking;

use self::asking::Asking;
use self::tools::Tool;
use crate::api_keys::ApiKeys;
use crate::api_keys::claude::Reachable;
use crate::encryption::Uuid;
use crate::json::{ Json , Object };
use crate::log;
use crate::room::{ Held , Part };
use crate::wire::{ Dispatcher , Failure , Site };

/// Where the connector for everything is. That of an app has its slug after it.
pub const PATH: &str = "/_host/mcp";

/// The version in which each request says everything that it needs.
const MODERN: &str = "2026-07-28";
/// Those that begin with `initialize`, the newest first.
const WITH_START: [ &str; 2 ] = [ "2025-11-25" , "2025-06-18" ];

/// Where a request of the newest version says things about itself.
const VERSION: &str = "io.modelcontextprotocol/protocolVersion";
const ABILITIES: &str = "io.modelcontextprotocol/clientCapabilities";
const SERVER: &str = "io.modelcontextprotocol/serverInfo";

/// How long a client can keep the list of tools, in milliseconds. What is ticked or in an app can
/// change at any time.
const KEPT_FOR: u64 = 60_000;

/// The codes of the protocol for its own errors.
#[ derive( Clone , Copy , Debug , PartialEq , Eq ) ]
enum Code {
	NotJson = -32_700 ,
	BadRequest = -32_600 ,
	NoMethod = -32_601 ,
	BadParams = -32_602 ,
	Inside = -32_603 ,
	OtherHeader = -32_020 ,
	OtherVersion = -32_022 ,
}

/// An error of the protocol. What goes wrong in a tool is none, because Claude has to read that.
#[ derive( Debug ) ]
struct Wrong {
	status: u16 ,
	code: Code ,
	message: String ,
	data: Option<Json> ,
}

impl Wrong {
	fn new( status: u16 , code: Code , message: impl Into<String> ) -> Self {
		Self { status , code , message: message.into() , data: None }
	}
}

/// One request, without anything of HTTP.
pub struct Asked {
	/// The one that the header has, whichever of the two.
	pub key: String ,
	pub site: Site ,
	pub visitor: String ,
	/// The headers that repeat what is in the body.
	pub version: Option<String> ,
	pub method: Option<String> ,
	pub name: Option<String> ,
	pub body: Vec<u8> ,
	pub held: Held ,
	/// Of the memory for requests, for all with this key.
	pub part: Part ,
	/// What each request of a tool waits for.
	pub turns: Vec<Arc<Semaphore>> ,
}

/// What goes back.
#[ derive( Debug ) ]
pub struct Answer {
	pub status: u16 ,
	/// The body, if there is one.
	pub said: Option<Json> ,
	/// The memory of everything that it was made of.
	pub held: Vec<Held> ,
}

/// Answers Claude.
pub struct Mcp {
	dispatcher: Arc<Dispatcher> ,
	keys: Arc<ApiKeys> ,
}

impl fmt::Debug for Mcp {
	fn fmt( &self , out: &mut fmt::Formatter<'_> ) -> fmt::Result {
		out.write_str( "Mcp" )
	}
}

/// The app that an address is for, or nothing if it is no address of a connector.
#[ must_use ]
pub fn app_of( path: &str ) -> Option<Option<&str>> {
	let rest = path.strip_prefix( PATH )?;
	if rest.is_empty() {
		return Some( None );
	}
	rest.strip_prefix( '/' ).filter( |slug| !slug.is_empty() && !slug.contains( '/' ) ).map( Some )
}

impl Mcp {
	#[ must_use ]
	pub fn new( dispatcher: Arc<Dispatcher> , keys: Arc<ApiKeys> ) -> Arc<Self> {
		Arc::new( Self { dispatcher , keys } )
	}

	/// What a key opens. Whoever has none learns nothing else here.
	///
	/// # Errors
	///
	/// If it is not that of a connector, or for another address.
	pub async fn look( self: &Arc<Self> , key: &str , slug: Option<&str> ) -> Result<Opened , Failure> {
		let ( mcp , key ) = ( Arc::clone( self ) , key.to_owned() );
		let found = spawn_blocking( move || mcp.keys.connector( &key ) ).await;
		let found = found.map_err( anyhow::Error::from ).flatten().map_err( |error| {
			log!( "[error] a connector: {error:#}" );
			Failure::host_failed()
		})?;
		let found = found.ok_or_else( Failure::key_ended )?;
		let app = found.accounts.iter().flat_map( |account| &account.apps ).next();
		let is_here = match ( found.app , slug ) {
			( None , None ) => true ,
			( Some( _ ) , Some( slug ) ) => app.is_some_and( |app| app.slug == slug ) ,
			_ => false ,
		};
		if !is_here {
			let message =
				"This key is for another connector, or its app cannot be opened any more.";
			return Err( Failure::key_not_allowed( message ) );
		}
		Ok( Opened( found ) )
	}

	/// Answers one request.
	pub async fn answer( self: &Arc<Self> , opened: Opened , asked: Asked ) -> Answer {
		let Asked { key , site , visitor , version , method , name , body , held , part , turns } = asked;
		let headers = Headers { version , method , name };
		let read = Json::parse_request( &body , held );
		drop( body );
		let ( message , _held ) = match read {
			Ok( ( Json::Object( message ) , held ) ) => ( message , held ) ,
			Ok( _ ) => {
				let problem = "The body must be one message.";
				return write( &Json::Null , Err( Wrong::new( 400 , Code::BadRequest , problem ) ) );
			}
			Err( problem ) => {
				return write( &Json::Null , Err( Wrong::new( 400 , Code::NotJson , problem ) ) );
			}
		};
		let message = match Message::read( message ) {
			Ok( Some( message ) ) => message ,
			// Whatever a client only tells is nothing to do here.
			Ok( None ) => return Answer { status: 202 , said: None , held: Vec::new() } ,
			Err( wrong ) => return write( &Json::Null , Err( wrong ) ) ,
		};
		let asking = Asking {
			dispatcher: Arc::clone( &self.dispatcher ) ,
			key ,
			site ,
			visitor ,
			browser: opened.0.name.clone() ,
			action: Uuid::random() ,
			part ,
			turns ,
			held: Mutex::default() ,
		};
		let id = message.id.clone();
		let answer = write( &id , opened.0.run( &asking , &headers , message ).await );
		Answer {
			held: asking.held.into_inner().unwrap_or_else( PoisonError::into_inner ) ,
			..answer
		}
	}
}

/// What the key of a request opens.
pub struct Opened( Reachable );

fn write( id: &Json , outcome: Result<Json , Wrong> ) -> Answer {
	let answer = |status , said| Answer { status , said: Some( said ) , held: Vec::new() };
	let start = ( "jsonrpc" , "2.0".into() );
	match outcome {
		Ok( result ) => answer( 200 , Json::object( [ start , ( "id" , id.clone() ) , ( "result" , result ) ] ) ) ,
		Err( Wrong { status , code , message , data } ) => {
			let error = [
				( "code" , Json::Number( ( code as i32 ).to_string() ) ) ,
				( "message" , message.into() ) ,
			];
			let error = Json::object( error.into_iter().chain( data.map( |data| ( "data" , data ) ) ) );
			// One to which nothing can be said gets no ID, which is not the same as null.
			let id = ( *id != Json::Null ).then( || ( "id" , id.clone() ) );
			let parts = [ start , ( "error" , error ) ].into_iter().chain( id );
			answer( status , Json::object( parts ) )
		}
	}
}

struct Headers {
	version: Option<String> ,
	method: Option<String> ,
	name: Option<String> ,
}

/// A request that wants an answer.
struct Message {
	id: Json ,
	method: String ,
	params: Object ,
}

impl Message {
	fn read( mut fields: Object ) -> Result<Option<Self> , Wrong> {
		let wrong = |message: &str| Wrong::new( 400 , Code::BadRequest , message );
		if fields.remove( "jsonrpc" ) != Some( "2.0".into() ) {
			return Err( wrong( "jsonrpc must be 2.0." ) );
		}
		let method = match fields.remove( "method" ) {
			Some( Json::Text( method ) ) => method ,
			// An answer to something that the host never asked.
			None if fields.contains_key( "result" ) || fields.contains_key( "error" ) => {
				return Ok( None );
			}
			_ => return Err( wrong( "method must be a text." ) ) ,
		};
		let id = match fields.remove( "id" ) {
			None => return Ok( None ) ,
			Some( id @ Json::Text( _ ) ) => id ,
			Some( Json::Number( id ) ) if id.parse::<i64>().is_ok() => Json::Number( id ) ,
			Some( _ ) => return Err( wrong( "id must be a text or a whole number." ) ) ,
		};
		let params = match fields.remove( "params" ) {
			None => Object::new() ,
			Some( Json::Object( params ) ) => params ,
			Some( _ ) => {
				return Err( Wrong::new( 400 , Code::BadParams , "params must be an object." ) );
			}
		};
		Ok( Some( Self { id , method , params } ) )
	}

	/// Whether it is of the newest version, once everything that this version wants is there.
	fn is_modern( &self , headers: &Headers ) -> Result<bool , Wrong> {
		let about = match self.params.get( "_meta" ) {
			Some( Json::Object( about ) ) => Some( about ) ,
			_ => None ,
		};
		let version = about.and_then( |about| about.get( VERSION ) );
		let unknown = |asked: &str| {
			// The same as in the answer to `server/discover`. For the older ones a client begins anew.
			let older = if version.is_some() { &[][ .. ] } else { &WITH_START[ .. ] };
			let all = [ MODERN ].iter().chain( older ).map( |one| Json::from( *one ) );
			let data = [ ( "supported" , Json::List( all.collect() ) ) , ( "requested" , asked.into() ) ];
			Wrong {
				data: Some( Json::object( data ) ) ,
				..Wrong::new( 400 , Code::OtherVersion , "Unsupported protocol version" )
			}
		};
		let Some( version ) = version else {
			return match headers.version.as_deref() {
				Some( MODERN ) => {
					let message = format!( "_meta must have {VERSION}." );
					Err( Wrong::new( 400 , Code::BadParams , message ) )
				}
				Some( other ) if self.method != "initialize" && !WITH_START.contains( &other ) => {
					Err( unknown( other ) )
				}
				_ => Ok( false ) ,
			};
		};
		let Json::Text( version ) = version else {
			return Err( Wrong::new( 400 , Code::BadParams , format!( "{VERSION} must be a text." ) ) );
		};
		same( "MCP-Protocol-Version" , headers.version.as_deref() , version )?;
		if version != MODERN {
			return Err( unknown( version ) );
		}
		if !matches!( about.and_then( |about| about.get( ABILITIES ) ) , Some( Json::Object( _ ) ) ) {
			let message = format!( "_meta must have {ABILITIES}." );
			return Err( Wrong::new( 400 , Code::BadParams , message ) );
		}
		same( "Mcp-Method" , headers.method.as_deref() , &self.method )?;
		if self.method == "tools/call"
			&& let Some( Json::Text( name ) ) = self.params.get( "name" )
		{
			let sent = headers.name.as_deref().map( open_header );
			same( "Mcp-Name" , sent.as_deref() , name )?;
		}
		Ok( true )
	}
}

/// Checks a header that repeats something, so that whatever looks only at headers on the way sees
/// what is really asked.
fn same( header: &str , sent: Option<&str> , wanted: &str ) -> Result<() , Wrong> {
	let problem = match sent {
		Some( sent ) if sent == wanted => return Ok( () ) ,
		Some( _ ) => "is not what is in the body." ,
		None => "is missing." ,
	};
	Err( Wrong::new( 400 , Code::OtherHeader , format!( "The header {header} {problem}" ) ) )
}

/// Reads a header that can have any letters, which is then written as `=?base64?…?=`.
fn open_header( sent: &str ) -> String {
	let inside = sent.strip_prefix( "=?base64?" ).and_then( |rest| rest.strip_suffix( "?=" ) );
	let opened = inside.and_then( |inside| STANDARD.decode( inside ).ok() );
	opened.and_then( |raw| String::from_utf8( raw ).ok() ).unwrap_or_else( || sent.to_owned() )
}

fn about_host() -> Json {
	Json::object( [ ( "name" , "projectlambda".into() ) , ( "version" , env!( "CARGO_PKG_VERSION" ).into() ) ] )
}

impl Reachable {
	async fn run(
		self ,
		asking: &Asking ,
		headers: &Headers ,
		message: Message ,
	) -> Result<Json , Wrong> {
		let is_modern = message.is_modern( headers )?;
		let can = || Json::object( [ ( "tools" , Json::object( [] ) ) ] );
		let result = match message.method.as_str() {
			"server/discover" if is_modern => Json::object( [
				( "supportedVersions" , Json::List( vec![ MODERN.into() ] ) ) ,
				( "capabilities" , can() ) ,
				( "instructions" , self.instructions().into() ) ,
			]) ,
			"initialize" if !is_modern => {
				let wanted = match message.params.get( "protocolVersion" ) {
					Some( Json::Text( wanted ) ) => wanted.as_str() ,
					_ => {
						let message = "protocolVersion must be a text.";
						return Err( Wrong::new( 400 , Code::BadParams , message ) );
					}
				};
				let version = WITH_START.into_iter().find( |one| *one == wanted );
				Json::object( [
					( "protocolVersion" , version.unwrap_or( WITH_START[ 0 ] ).into() ) ,
					( "capabilities" , can() ) ,
					( "serverInfo" , about_host() ) ,
					( "instructions" , self.instructions().into() ) ,
				])
			}
			"ping" if !is_modern => Json::object( [] ) ,
			"tools/list" => {
				if message.params.get( "cursor" ).is_some_and( |cursor| *cursor != Json::Null ) {
					return Err( Wrong::new( 400 , Code::BadParams , "There is no such cursor." ) );
				}
				let tools = self.tools().iter().map( Tool::to_json ).collect();
				Json::object( [ ( "tools" , Json::List( tools ) ) ] )
			}
			"tools/call" => self.call( asking , message.params ).await? ,
			_ => {
				// The older versions know 404 only for a session that ended.
				let status = if is_modern { 404 } else { 200 };
				return Err( Wrong::new( status , Code::NoMethod , "There is no such method." ) );
			}
		};
		let Json::Object( mut result ) = result else {
			return Err( Wrong::new( 500 , Code::Inside , "The host failed." ) );
		};
		if is_modern {
			result.insert( "resultType".to_owned() , "complete".into() );
			result.insert( "_meta".to_owned() , Json::object( [ ( SERVER , about_host() ) ] ) );
			if message.method != "tools/call" {
				result.insert( "ttlMs".to_owned() , KEPT_FOR.into() );
				result.insert( "cacheScope".to_owned() , "private".into() );
			}
		}
		Ok( Json::Object( result ) )
	}

	async fn call( &self , asking: &Asking , mut params: Object ) -> Result<Json , Wrong> {
		let wrong = |message: String| Wrong::new( 400 , Code::BadParams , message );
		let Some( Json::Text( name ) ) = params.remove( "name" ) else {
			return Err( wrong( "name must be a text.".to_owned() ) );
		};
		let input = match params.remove( "arguments" ) {
			None | Some( Json::Null ) => Object::new() ,
			Some( Json::Object( input ) ) => input ,
			Some( _ ) => return Err( wrong( "arguments must be an object.".to_owned() ) ) ,
		};
		let tools = self.tools();
		let tool = tools.iter().find( |tool| tool.name == name );
		let tool =
			tool.ok_or_else( || Wrong { status: 200 , ..wrong( format!( "Unknown tool: {name}" ) ) } )?;
		let outcome = match tool.check( &input ) {
			Ok( () ) => self.use_tool( asking , tool , input ).await ,
			Err( failure ) => Err( failure ) ,
		};
		Ok( match outcome {
			Ok( content ) => {
				Json::object( [ ( "content" , Json::List( content ) ) , ( "isError" , false.into() ) ] )
			}
			Err( failure ) => Json::object( [
				( "content" , Json::List( vec![ tools::text( tools::problem( &failure ) ) ] ) ) ,
				( "isError" , true.into() ) ,
			]) ,
		})
	}
}
