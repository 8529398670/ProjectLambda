use hyper::HeaderMap;
use hyper::header::{ HeaderName , HeaderValue };

use crate::encryption::Uuid;
use crate::outside::Hosts;
use crate::wire::Site;

/// What a page may do, for the headers of its files.
#[ derive( Clone , Debug , Default ) ]
pub struct Allowed {
	/// The sites that it lists.
	pub hosts: Hosts ,
	/// Whether it can run WebAssembly.
	pub wasm: bool ,
}

/// Which group of addresses a path belongs to. The headers follow from it alone, so
/// an answer that is an error has them too.
#[ derive( Clone , Copy , Debug , PartialEq , Eq ) ]
pub enum PathKind<'a> {
	/// The shell's one HTML file, at every address of an app.
	ShellPage ,
	ShellFile ,
	Library ,
	/// The script that opens the shell without the host.
	Worker ,
	/// With the start of its address, up to and including the / after its secret.
	PageFile( &'a str ) ,
	/// The API, the sealed connection, the health check, and everything unknown under /_host/.
	Other ,
}

pub const HOST_PREFIX: &str = "/_host/";
pub const SHELL_PREFIX: &str = "/_host/shell/";
pub const LIBRARY_PREFIX: &str = "/_host/lib/";
/// The address of a font has a hash of its contents after the `?`, so what is at one
/// never changes.
const FONTS_PREFIX: &str = "/_host/lib/vendor/fonts/";
/// The addresses of incoming webhooks.
pub const INCOMING_PREFIX: &str = "/_host/hooks/in/";
const FILES_PREFIX: &str = "/_host/files/";
pub const WORKER_PATH: &str = "/_host/worker.js";

/// The shell's own addresses under /_host/.
pub const SHELL_PAGES: [ &str; 30 ] = [
	"/_host/allow" ,
	"/_host/services" ,
	"/_host/sites" ,
	"/_host/connected" ,
	"/_host/sign-in" ,
	"/_host/join" ,
	"/_host/pass" ,
	"/_host/setup" ,
	"/_host/account" ,
	"/_host/attention" ,
	"/_host/trash" ,
	"/_host/apps" ,
	"/_host/collections" ,
	"/_host/instances" ,
	"/_host/people" ,
	"/_host/repos" ,
	"/_host/logs" ,
	"/_host/jobs" ,
	"/_host/keys" ,
	"/_host/usage" ,
	"/_host/security" ,
	"/_host/backups" ,
	"/_host/activity" ,
	"/_host/notes" ,
	"/_host/reports" ,
	"/_host/look" ,
	"/_host/notices" ,
	"/_host/home-screen" ,
	"/_host/copies" ,
	"/_host/mirrors" ,
];
/// Behind this, with the ID of a notification, is what it is about.
const NOTICE_PREFIX: &str = "/_host/notices/";
/// Those of them that an app's own address has too.
const SHELL_PAGES_OF_AN_APP: [ &str; 5 ] =
	[ "/_host/sign-in" , "/_host/pass" , "/_host/trash" , "/_host/notices" , "/_host/home-screen" ];

pub fn kind_of<'a>( path: &'a str , site: &Site ) -> PathKind<'a> {
	let pages: &[ &str ] = if site.app.is_some() { &SHELL_PAGES_OF_AN_APP } else { &SHELL_PAGES };
	let is_notice = path.strip_prefix( NOTICE_PREFIX ).is_some_and( |id| id.parse::<Uuid>().is_ok() );
	if path == "/_host" {
		PathKind::Other
	} else if !path.starts_with( HOST_PREFIX ) || pages.contains( &path ) || is_notice {
		PathKind::ShellPage
	} else if path.starts_with( SHELL_PREFIX ) {
		PathKind::ShellFile
	} else if path.starts_with( LIBRARY_PREFIX ) {
		PathKind::Library
	} else if path == WORKER_PATH {
		PathKind::Worker
	} else {
		page_files( path ).map_or( PathKind::Other , PathKind::PageFile )
	}
}

/// The secret goes into a header, so nothing but the characters it can have may
/// pass. Whether it is a real one is checked when the file is served.
fn page_files( path: &str ) -> Option<&str> {
	let ( secret , _ ) = path.strip_prefix( FILES_PREFIX )?.split_once( '/' )?;
	let good = |byte: u8| byte.is_ascii_alphanumeric() || matches!( byte , b'-' | b'_' );
	( ( 1..=128 ).contains( &secret.len() ) && secret.bytes().all( good ) )
		.then( || &path[ ..=FILES_PREFIX.len() + secret.len() ] )
}

/// Puts on an answer everything that depends only on its address, and for the file of a page on
/// what the page may do.
pub fn set_headers(
	headers: &mut HeaderMap ,
	path: &str ,
	site: &Site ,
	https: bool ,
	allowed: &Allowed ,
) {
	let kind = kind_of( path , site );
	let address = &site.address;
	let mut set = |name: &'static str , value: &str| {
		// The address was checked at the start and the path just now.
		let value = HeaderValue::from_str( value ).expect( "every value is plain text" );
		headers.insert( HeaderName::from_static( name ) , value );
	};

	set( "x-content-type-options" , "nosniff" );
	set( "x-robots-tag" , "noindex, nofollow" );
	set( "referrer-policy" , "no-referrer" );
	if https {
		// One year, and not for other names: the domain is shared with other apps.
		set( "strict-transport-security" , "max-age=31536000" );
	}

	match kind {
		PathKind::ShellPage => {
			set( "content-security-policy" , &shell_policy( address ) );
			// The panels of the shell use these. No frame ever gets them.
			set(
				"permissions-policy" ,
				"camera=(self), microphone=(self), geolocation=(self), payment=(), usb=()" ,
			);
		}
		PathKind::PageFile( files ) => {
			set( "content-security-policy" , &page_policy( address , files , allowed ) );
		}
		PathKind::Worker => {
			// It asks the host for the files that it keeps, and nobody else for anything.
			set( "content-security-policy" , "default-src 'none'; connect-src 'self'" );
			set( "service-worker-allowed" , "/" );
		}
		// None of these is a page. If one is opened as if it were, it can do nothing.
		// What a lambda answers to a webhook is at the address of the host.
		_ if path.starts_with( INCOMING_PREFIX ) => {
			set(
				"content-security-policy" ,
				"sandbox; default-src 'none'; frame-ancestors 'none'" ,
			);
		}
		_ => set( "content-security-policy" , "default-src 'none'; frame-ancestors 'none'" ) ,
	}

	if !matches!( kind , PathKind::PageFile( _ ) ) {
		set( "x-frame-options" , "DENY" );
	}

	// A locked page has no origin of its own, so to the browser even its own files
	// come from another site.
	if matches!( kind , PathKind::PageFile( _ ) | PathKind::Library ) {
		set( "access-control-allow-origin" , "*" );
		set( "cross-origin-resource-policy" , "cross-origin" );
	} else {
		set( "cross-origin-resource-policy" , "same-origin" );
	}

	// Cloudflare adds scripts of its own to HTML unless it is told not to.
	match kind {
		PathKind::ShellPage | PathKind::Other => {
			set( "cache-control" , "private, no-store, no-transform" );
		}
		PathKind::Library if path.starts_with( FONTS_PREFIX ) => {
			set( "cache-control" , "private, max-age=31536000, immutable, no-transform" );
		}
		_ => set( "cache-control" , "private, no-cache, no-transform" ) ,
	}
}

/// Lets a page of another origin read an answer, if a client of an app runs there. It never lets the
/// browser add a cookie, so whoever is signed in here has nothing to do with it.
pub( super ) fn let_client( headers: &mut HeaderMap , origin: &str , is_preflight: bool ) {
	let mut set = |name: &'static str , value: &str| {
		let value = HeaderValue::from_str( value ).expect( "only what is on a list gets here" );
		headers.insert( HeaderName::from_static( name ) , value );
	};
	set( "access-control-allow-origin" , origin );
	set( "vary" , "Origin" );
	if is_preflight {
		set( "access-control-allow-methods" , "GET, POST" );
		set( "access-control-allow-headers" , "authorization, content-type, idempotency-key" );
		set( "access-control-max-age" , "600" );
	}
}

pub( super ) fn shell_policy( address: &str ) -> String {
	[
		"default-src 'none'" ,
		// libsodium is WebAssembly. This allows that and no eval.
		"script-src 'self' 'wasm-unsafe-eval'" ,
		"style-src 'self'" ,
		"img-src 'self' data: blob:" ,
		"font-src 'self'" ,
		"connect-src 'self'" ,
		"manifest-src 'self'" ,
		&format!( "frame-src {address}" ) ,
		"frame-ancestors 'none'" ,
		"form-action 'none'" ,
		"base-uri 'none'" ,
	]
	.join( "; " )
}

/// Locks a page by header as well as by its frame's attribute, so its file is
/// locked too when someone opens its address directly.
fn page_policy( address: &str , files: &str , allowed: &Allowed ) -> String {
	let own = format!( "{address}{files}" );
	let library = format!( "{address}{LIBRARY_PREFIX}" );
	// Never for scripts, because one from another site could act as the page.
	let hosts = &allowed.hosts;
	// This allows WebAssembly and no eval.
	let wasm = if allowed.wasm { " 'wasm-unsafe-eval'" } else { "" };
	let ( others , sockets ) = ( hosts.sources( "https" ) , hosts.sources( "wss" ) );
	[
		"sandbox allow-scripts allow-forms allow-modals" ,
		"default-src 'none'" ,
		&format!( "script-src {own} {library}{wasm}" ) ,
		&format!( "style-src {own} {library}{others}" ) ,
		&format!( "img-src {own} {library} data: blob:{others}" ) ,
		&format!( "media-src {own} blob:{others}" ) ,
		&format!( "font-src {own} {library}{others}" ) ,
		&format!( "connect-src {own}{others}{sockets}" ) ,
		"worker-src blob:" ,
		"form-action 'none'" ,
		"base-uri 'none'" ,
		&format!( "frame-ancestors {address}" ) ,
	]
	.join( "; " )
}
