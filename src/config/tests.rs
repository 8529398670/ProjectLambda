use std::os::unix::fs::PermissionsExt as _;

use tempfile::TempDir;

use super::command::{ init , quote };
use super::*;

const GOOD: &str = "address: https://lambda.example.com\n";
const EXAMPLE: &str = include_str!( "../../config/config.example.yaml" );

fn read( text: &str ) -> Parsed {
	parse( text , Path::new( "/project/config/config.yaml" ) )
}

/// What the settings of sandboxes are without a file.
pub( crate ) fn sandboxes() -> Sandboxes {
	read( GOOD ).settings.sandboxes
}

/// Everything the example says has to be what the host does without it.
#[ test ]
fn the_example_holds_the_defaults() {
	let filled = EXAMPLE.replacen( "address: \"\"" , GOOD.trim() , 1 );
	let ( mut example , nothing ) = ( read( &filled ) , read( GOOD ) );
	for parsed in [ &example , &nothing ] {
		assert!(
			parsed.warnings.is_empty() && parsed.problems.is_empty() ,
			"{:?}" ,
			parsed.problems
		);
	}
	// Without a level there, the owner is not asked about one. Balanced is what counts anyway.
	assert_eq!( example.settings.level.take() , Some( crate::pick::Level::Balanced ) );
	assert_eq!( example.settings , nothing.settings );
	let settings = nothing.settings;
	assert_eq!( ( settings.doc_size , settings.link_lasts ) , ( 1_000_000 , 30 * MINUTE ) );
	#[ cfg( not( feature = "container" ) ) ]
	assert_eq!( settings.data_dir , Path::new( "/project/data" ) );
}

#[ test ]
fn good_files() {
	for text in [
		GOOD ,
		"address: http://localhost\n" ,
		"address: http://localhost:7363\n" ,
		"address: http://127.0.0.1:7363\n" ,
		&format!( "{GOOD}listen:\nsizes:\ndisk:\nrepos: {{}}\n" ) ,
		&format!( "{GOOD}listen: {{trusted_proxies: [172.31.27.0/24, \"::1\"]}}\n" ) ,
		&format!( "{GOOD}listen: {{trusted_proxies: []}}\n" ) ,
		&format!( "{GOOD}docker: {{cpus: 0.5}}\n" ) ,
	] {
		let parsed = read( text );
		assert_eq!( ( parsed.warnings , parsed.problems ) , ( vec![] , vec![] ) , "{text}" );
	}
}

#[ test ]
fn addresses() {
	for ( text , want ) in [
		( "https://Lambda.Example.com" , "https://lambda.example.com" ) ,
		( "http://localhost:80" , "http://localhost" ) ,
	] {
		let parsed = read( &format!( "address: {text}" ) );
		assert_eq!( ( parsed.settings.address.as_str() , parsed.problems ) , ( want , vec![] ) );
	}
	for text in [
		"\"\"" ,
		"lambda.example.com" ,
		"http://lambda.example.com" ,
		"https://lambda.example.com/" ,
		"https://lambda.example.com/a" ,
		"https://lambda.example.com:8443" ,
		"https://localhost" ,
		"https://10.0.0.1" ,
		"https://a_b.example.com" ,
		"https://" ,
		"https://user@example.com" ,
		"https://example.com?x" ,
		"https://example.com:80" ,
		"http://localhost:0" ,
		"http://localhost:70000" ,
		"http://localhost/" ,
		"http://localhost.example.com" ,
		"ftp://example.com" ,
		"\"https://example.com; script-src *\"" ,
		"\"https://example.com\\n\"" ,
	] {
		let problems = read( &format!( "# a comment\naddress: {text}" ) ).problems;
		assert!( problems.len() == 1 && problems[ 0 ].line == 2 , "{text} gave {problems:?}" );
	}
}

#[ test ]
fn bad_values_name_their_line() {
	for ( text , line , says ) in [
		( "listen:\n  port: 0" , 3 , "listen.port" ) ,
		( "listen:\n  port: 65536" , 3 , "listen.port" ) ,
		( "listen:\n  port: +80" , 3 , "listen.port" ) ,
		( "listen:\n  port: 73.5" , 3 , "listen.port" ) ,
		( "listen:\n  port: [1]" , 3 , "listen.port" ) ,
		( "listen:\n  trusted_proxies: 127.0.0.1" , 3 , "listen.trusted_proxies" ) ,
		( "listen:\n  trusted_proxies: [everyone]" , 3 , "listen.trusted_proxies" ) ,
		( "listen: 7363" , 2 , "listen" ) ,
		( "sandboxes:\n  runner: docker" , 3 , "sandboxes.runner" ) ,
		( "signing_in:\n  tries: -1" , 3 , "signing_in.tries" ) ,
		( "signing_in:\n  link_lasts: 30" , 3 , "signing_in.link_lasts" ) ,
		( "signing_in:\n  link_lasts: 0m" , 3 , "from 1m to 30d" ) ,
		( "sizes:\n  doc: 1 MB" , 3 , "sizes.doc" ) ,
		( "sizes:\n  doc: -1MB" , 3 , "sizes.doc" ) ,
		( "sizes:\n  doc: 1.5MB" , 3 , "sizes.doc" ) ,
		( "sizes:\n  doc: MB" , 3 , "sizes.doc" ) ,
		( "sizes:\n  call: 99999999999999999GB" , 3 , "sizes.call" ) ,
		( "sizes:\n  call: 11MB" , 3 , "sizes.call" ) ,
		( "sizes:\n  batch: 0" , 3 , "sizes.batch" ) ,
		( "sizes:\n  doc: 7MB" , 3 , "sizes.doc" ) ,
		( "disk: lots" , 2 , "disk" ) ,
		( "disk: 1GB\ndisk: 2GB" , 3 , "twice" ) ,
		( "repos:\n  tools: {}" , 3 , "needs either an address or a folder" ) ,
		( "repos:\n  Tools: {folder: x}" , 3 , "lowercase" ) ,
		( "docker:\n  bind_address: all" , 3 , "docker.bind_address" ) ,
		( "docker:\n  network: a b" , 3 , "docker.network" ) ,
		( "docker:\n  subnet: 172.31.27.1/24" , 3 , "docker.subnet" ) ,
		( "docker:\n  gateway: 10.0.0.1" , 3 , "docker.gateway" ) ,
		( "docker:\n  cpus: NaN" , 3 , "docker.cpus" ) ,
		( "docker:\n  memory: 512" , 3 , "docker.memory" ) ,
		( "sandboxes:\n  memory: 100MB" , 3 , "sandboxes.memory" ) ,
		( "sandboxes:\n  one: {memory: 9GB}" , 3 , "sandboxes.one" ) ,
		( "sandboxes:\n  nested: {memory: 8GB}" , 0 , "sandboxes.one" ) ,
		( "sandboxes:\n  nested: {depth: 0}" , 3 , "sandboxes.nested.depth" ) ,
		( "logs:\n  a_day: 1KB" , 3 , "logs.a_day" ) ,
		( "locks:\n  last: 0s" , 3 , "locks.last" ) ,
		( "slow_lambdas:\n  calls: 201" , 3 , "slow_lambdas.calls" ) ,
		( "slow_lambdas:\n  time: 0ms" , 3 , "slow_lambdas.time" ) ,
		( "keeping:\n  retry_keys: 1s" , 3 , "keeping.retry_keys" ) ,
		( "sandboxes:\n  used_for: 0s" , 3 , "sandboxes.used_for" ) ,
		( "sandboxes:\n  private_addresses: [nas.local]" , 3 , "sandboxes.private_addresses" ) ,
		( "sandboxes:\n  ready:\n    most: 0" , 4 , "sandboxes.ready.most" ) ,
		( "people:\n  queue: 2000" , 3 , "people.queue" ) ,
		( "sandboxes:\n  cpu: 1.5" , 3 , "sandboxes.cpu" ) ,
		( "builds:\n  time: 1s" , 3 , "builds.time" ) ,
		( "builds:\n  disk: 1MB" , 3 , "builds.disk" ) ,
		( "builds:\n  hosts:\n    - docker.io\n    - https://a.com" , 5 , "without https://" ) ,
		( "images: 1" , 2 , "images" ) ,
		( "tests:\n  machine: -oProxyCommand=x" , 3 , "tests.machine" ) ,
	] {
		let problems = read( &format!( "{GOOD}{text}" ) ).problems;
		let found = problems.iter().any( |one| one.line == line && one.message.contains( says ) );
		assert!( found , "{text} gave {problems:?}" );
	}
	assert_eq!( read( "listen: {port: 80}" ).problems[ 0 ].line , 0 );
	assert_eq!(
		read( "- a list" ).problems[ 0 ].to_string().split( " must" ).next() ,
		Some( "line 1: the file" )
	);
}

#[ test ]
fn mistakes_and_warnings() {
	let broken = read( &format!( "{GOOD}listen: {{port: 1\nsizes: ]" ) ).problems;
	assert!( broken.len() == 1 && broken[ 0 ].line > 0 , "{broken:?}" );
	assert_eq!( read( "address: x\nlisten: {port: x}\ndisk: x" ).problems.len() , 3 );

	let unknown = "cloud: {to: drive}\nlisten:\n  prot: 80\nrepos:\n  a: {folder: a, branch: b}";
	let parsed = read( &format!( "{GOOD}{unknown}" ) );
	assert_eq!( parsed.problems , [] );
	let names: Vec<_> = parsed.warnings.iter().map( ToString::to_string ).collect();
	let names: Vec<_> = names.iter().filter_map( |text| text.split( " is " ).next() ).collect();
	assert_eq!( names , [ "line 4: listen.prot" , "line 6: repos.a.branch" , "line 2: cloud" ] );
}

#[ test ]
fn init_makes_both_files_and_keeps_them() {
	let folder = TempDir::new().unwrap();
	let path = folder.path().join( "config/config.yaml" );
	let out = &mut Vec::new();
	assert!( load_file( &path ).unwrap_err().to_string().contains( "host config init" ) );
	init( &path , Some( "http://localhost:7363" ) , EXAMPLE , out ).unwrap();
	let ( settings , _ ) = load_file( &path ).unwrap();
	assert_eq!( ( settings.address.as_str() , settings.https ) , ( "http://localhost:7363" , false ) );
	let ( first , made ) = load_secret( &settings ).unwrap();
	assert!( !made );
	for file in [ &settings.file , &settings.secret_file ] {
		assert_eq!( fs::metadata( file ).unwrap().permissions().mode() & 0o777 , 0o600 );
	}
	let before = fs::read( &path ).unwrap();
	init( &path , Some( "http://localhost:1" ) , EXAMPLE , out ).unwrap();
	assert_eq!( fs::read( &path ).unwrap() , before );
	assert!( load_secret( &settings ).unwrap().0 == first );
	assert_eq!( path.parent().unwrap().read_dir().unwrap().count() , 2 );
}

#[ test ]
fn init_without_an_address_does_not_start() {
	let folder = TempDir::new().unwrap();
	let path = folder.path().join( "config/config.yaml" );
	init( &path , None , EXAMPLE , &mut Vec::new() ).unwrap();
	let error = load_file( &path ).unwrap_err().to_string();
	assert!( error.contains( "https://lambda.example.com" ) , "{error}" );
	let other = folder.path().join( "other/config.yaml" );
	assert!( init( &other , Some( "lambda.example.com" ) , EXAMPLE , &mut Vec::new() ).is_err() );
	assert!( !other.exists() );
}

#[ test ]
fn the_secret_is_never_replaced() {
	let folder = TempDir::new().unwrap();
	let mut settings = read( GOOD ).settings;
	settings.secret_file = folder.path().join( "secret.key" );
	settings.data_dir = folder.path().to_owned();
	let database = folder.path().join( crate::store::HOST_FILE );
	fs::write( &database , "" ).unwrap();
	assert!( load_secret( &settings ).unwrap_err().to_string().contains( "backup" ) );
	fs::remove_file( &database ).unwrap();
	// A folder that cannot be looked into may hold a database. A file in its place
	// gives an error too, also to root.
	settings.data_dir = folder.path().join( "file" );
	fs::write( &settings.data_dir , "" ).unwrap();
	assert!( load_secret( &settings ).is_err() && !settings.secret_file.exists() );
	for text in [ "" , "zz" , &"a".repeat( 63 ) , &"a".repeat( 66 ) , &"+a".repeat( 32 ) ] {
		fs::write( &settings.secret_file , text ).unwrap();
		assert!( load_secret( &settings ).is_err() , "took {text}" );
	}
}

#[ test ]
fn shell_values_are_quoted() {
	assert_eq!( quote( "a'; rm -rf $HOME `x`" ) , r"'a'\''; rm -rf $HOME `x`'" );
}
