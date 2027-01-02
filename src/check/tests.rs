use std::fs::{ self , Permissions };
use std::os::unix::fs::{ PermissionsExt as _ , symlink };
use std::path::Path;
use std::process::Command;

use tempfile::TempDir;

use super::*;

/// The pages and lambdas that an import would refuse.
pub fn refused( folder: &Path ) -> BTreeSet<String> {
	let errors = check( folder , None ).unwrap().findings.into_iter().filter( |one| one.is_error );
	// The first two parts of the path are the folder of the page or the lambda.
	errors.map( |one| one.file.split( '/' ).take( 2 ).collect::<Vec<_>>().join( "/" ) ).collect()
}

struct Repo( TempDir );

impl Repo {
	/// Has a page that uses everything it can, and a lambda.
	fn good() -> Self {
		let repo = Self( TempDir::new().unwrap() );
		repo.git( &[ "init" , "--quiet" , "--initial-branch=main" ] );
		let index = "<!doctype html>\n<link rel=\"stylesheet\" href=\"/_host/lib/host.css\">\n\
			<link rel=\"stylesheet\" href=\"css/style.css?1\">\n<script src=\"/_host/lib/host.js\"></script>\n\
			<script type=\"module\" src=\"./app.js\"></script>\n<script type=\"application/json\">{}</script>\n\
			<h1 data-i18n=\"board.add\"></h1><img alt=\"\" src=\"https://pictures.example.com/a.png\">\n\
			<a href=\"https://example.org\">out</a><!-- <p onclick=\"a()\"> -->\n";
		repo.write( "pages/board/index.html" , index );
		let app = "// eval( localStorage )\nconst CARDS = \"cards\";\nawait host.docs.set( CARDS , id , {} );\n\
			host.docs.list( \"reports\" );\nhost.text( `board.${ id }` );\nhost.call( \"lambdas/sort\" );\n\
			fetch( \"https://pictures.example.com/\" );\nsay( \"document.cookie\" );\nmy.eval( /'/ );\n\
			host.docs.batch( [ { verb: \"docs.create\" , input: { collection: \"cards\" } } ] );\n";
		repo.write( "pages/board/app.js" , app );
		repo.write( "pages/board/vendor/lib.js" , "eval( localStorage )" );
		repo.write( "pages/board/css/style.css" , "/* url(https://a.com) */ p { color: red }" );
		repo.write( "pages/board/language.yaml" , "board: {add: Add}\n" );
		let config = "collections: {cards: write, reports: read}\nlambdas:\n  - lambdas/sort\n\
			allowed_hosts: [pictures.example.com]\nguide: guide.md\n";
		repo.write( "pages/board/config.yaml" , config );
		repo.write( "pages/board/guide.md" , "cards has the cards.\n" );
		repo.write(
			"lambdas/sort/main" ,
			"#!/bin/sh\n# {\"collection\": \"none\"}\necho '{\"collection\": \"cards\"}'\n" ,
		);
		repo.write(
			"lambdas/sort/config.yaml" ,
			"collections: {cards: write}\nshared: [shared/dates]\ndescription: Sorts the cards\ninput: {type: object}\n" ,
		);
		repo.write( "shared/dates/dates.sh" , "" );
		repo
	}

	fn git( &self , words: &[ &str ] ) -> String {
		let mut command = Command::new( "git" );
		command.env( "GIT_CONFIG_GLOBAL" , "/dev/null" ).env( "GIT_CONFIG_NOSYSTEM" , "1" );
		for name in [ "AUTHOR" , "COMMITTER" ] {
			command.env( format!( "GIT_{name}_NAME" ) , "Test" );
			command.env( format!( "GIT_{name}_EMAIL" ) , "test@example.com" );
		}
		let output = command.arg( "-C" ).arg( self.0.path() ).args( words ).output().unwrap();
		assert!( output.status.success() , "{words:?}: {output:?}" );
		String::from_utf8( output.stdout ).unwrap().trim().to_owned()
	}

	fn write( &self , path: &str , text: &str ) {
		let path = self.0.path().join( path );
		fs::create_dir_all( path.parent().unwrap() ).unwrap();
		fs::write( &path , text ).unwrap();
		if path.ends_with( "main" ) {
			fs::set_permissions( path , Permissions::from_mode( 0o755 ) ).unwrap();
		}
	}

	fn add( &self , path: &str , more: &str ) {
		let old = fs::read_to_string( self.0.path().join( path ) ).unwrap();
		self.write( path , &( old + more ) );
	}

	/// The result of the command, with what it wrote.
	fn check( &self ) -> ( bool , String ) {
		let mut out = Vec::new();
		let is_good = run( self.0.path() , false , None , &mut out ).is_ok();
		( is_good , String::from_utf8( out ).unwrap() )
	}
}

#[ test ]
fn a_good_repo() {
	let repo = Repo::good();
	assert_eq!(
		repo.check() ,
		(
			true ,
			"The host would take all of it: 1 page and 1 lambda, with 0 warnings\n".to_owned()
		)
	);
}

/// A lambda whose source is beside its main.wasm says which files that one was built from.
#[ test ]
fn a_program_that_is_older_than_its_source() {
	let repo = Repo::good();
	let config = "description: Adds\ninput: {type: object}\nshared: [shared/dates]\n";
	repo.write( "lambdas/sums/config.yaml" , config );
	repo.write( "lambdas/sums/Cargo.toml" , "" );
	repo.write( "lambdas/sums/src/main.rs" , "fn main() {}\n" );
	repo.write( "lambdas/sums/main.wasm" , "\0asm\u{1}\0\0\0" );
	let warns = |why: &str| {
		let ( is_good , out ) = repo.check();
		assert!( is_good && out.starts_with( "lambdas/sums/main.wasm: warning: " ) , "{out}" );
		assert!( out.contains( why ) && out.contains( "1 warning" ) , "{out}" );
	};
	let build = || {
		let mut out = Vec::new();
		built_from( repo.0.path() , "lambdas/sums" , &mut out ).unwrap();
		repo.write( "lambdas/sums/main.wasm.from" , &String::from_utf8( out ).unwrap() );
		assert!( repo.check().1.contains( "0 warnings" ) , "{}" , repo.check().1 );
	};
	warns( "nothing says from which files" );
	build();
	// Its settings are no part of it, and its shared folders are.
	repo.add( "lambdas/sums/config.yaml" , "timeout: 5s\n" );
	assert!( repo.check().1.contains( "0 warnings" ) );
	repo.add( "lambdas/sums/src/main.rs" , "// More\n" );
	warns( "built from other files" );
	build();
	repo.write( "shared/dates/dates.sh" , "a" );
	warns( "built from other files" );
}

/// Each change to the good repo gives exactly one line that starts and goes on like this.
#[ test ]
fn every_kind_of_mistake() {
	type Change = ( &'static str , &'static str );
	let cases: &[ ( Change , &str , &str ) ] = &[
		// Folders that would not be imported.
		( ( "pages/new/app.js" , "" ) , "pages/new: error: " , "no index.html" ) ,
		( ( "lambdas/new/other" , "" ) , "lambdas/new: error: " , "no main" ) ,
		( ( "lambdas/sort/main.js" , "" ) , "lambdas/sort: error: " , "more than one of main, main.js" ) ,
		( ( "lambdas/New/main" , "" ) , "lambdas/New: error: " , "only lowercase" ) ,
		// Mistakes in a config.yaml.
		(
			( "+pages/board/config.yaml" , "colections: {}\n" ) ,
			"pages/board/config.yaml:6: warning: " ,
			"colections is not a setting" ,
		) ,
		(
			( "+pages/board/config.yaml" , "browser: [camera]\n" ) ,
			"pages/board/config.yaml:6: error: " ,
			"not supported yet" ,
		) ,
		(
			( "+lambdas/sort/config.yaml" , "timeout: soon\n" ) ,
			"lambdas/sort/config.yaml:5: error: " ,
			"a time such as" ,
		) ,
		( ( "config.yaml" , "\nretries: many\n" ) , "config.yaml:2: error: " , "whole number" ) ,
		(
			( "pages/board/language.yaml" , "board: {add: Add}\nlist: [1]\n" ) ,
			"pages/board/language.yaml:2: error: " ,
			"only names and texts" ,
		) ,
		// Names that lead nowhere.
		(
			( "+lambdas/sort/config.yaml" , "lambdas:\n  - lambdas/none\n" ) ,
			"lambdas/sort/config.yaml:6: warning: " ,
			"no lambda lambdas/none" ,
		) ,
		(
			(
				"lambdas/sort/config.yaml" ,
				"collections: {cards: write}\nshared:\n  - shared/none\n" ,
			) ,
			"lambdas/sort/config.yaml:3: error: " ,
			"lists shared/none" ,
		) ,
		// What the browser would block.
		(
			( "+pages/board/index.html" , "<script>a()</script>" ) ,
			"pages/board/index.html:9: warning: " ,
			"a file of its own" ,
		) ,
		(
			( "+pages/board/index.html" , "<p onclick='a()'>" ) ,
			"pages/board/index.html:9: warning: " ,
			"addEventListener" ,
		) ,
		(
			( "+pages/board/index.html" , "<a href='javascript:a()'>" ) ,
			"pages/board/index.html:9: warning: " ,
			"javascript:" ,
		) ,
		(
			( "+pages/board/index.html" , "<p style='color: red'>" ) ,
			"pages/board/index.html:9: warning: " ,
			"a class" ,
		) ,
		(
			( "+pages/board/index.html" , "<style>p {}</style>" ) ,
			"pages/board/index.html:9: warning: " ,
			".css file" ,
		) ,
		(
			( "+pages/board/index.html" , "<script src=https://a.com/a.js></script>" ) ,
			"pages/board/index.html:9: warning: " ,
			"never runs" ,
		) ,
		(
			( "+pages/board/index.html" , "<img alt=B src=//b.example.com/a.png>" ) ,
			"pages/board/index.html:9: warning: " ,
			"Add b.example.com to allowed_hosts" ,
		) ,
		(
			( "+pages/board/index.html" , "<iframe src=a.html></iframe>" ) ,
			"pages/board/index.html:9: warning: " ,
			"no <iframe>" ,
		) ,
		(
			( "+pages/board/index.html" , "<img alt=A src=/a.png>" ) ,
			"pages/board/index.html:9: warning: " ,
			"start without /" ,
		) ,
		(
			( "+pages/board/app.js" , "window.eval( a );" ) ,
			"pages/board/app.js:11: warning: eval" ,
			"made from text" ,
		) ,
		(
			( "+pages/board/app.js" , "new Function( a );" ) ,
			"pages/board/app.js:11: warning: Function" ,
			"made from text" ,
		) ,
		(
			( "+pages/board/app.js" , "setTimeout( 'a()' , 5 );" ) ,
			"pages/board/app.js:11: warning: " ,
			"a function" ,
		) ,
		(
			( "+pages/board/app.js" , "fetch( `https://c.com/${ a }` );" ) ,
			"pages/board/app.js:11: warning: " ,
			"Add c.com" ,
		) ,
		(
			( "+pages/board/app.js" , "new WebSocket( 'ws://pictures.example.com' );" ) ,
			"pages/board/app.js:11: warning: " ,
			"only over https and wss" ,
		) ,
		(
			( "+pages/board/app.js" , "import a from 'https://a.com/a.js';" ) ,
			"pages/board/app.js:11: warning: " ,
			"never runs" ,
		) ,
		(
			( "+pages/board/app.js" , "new RTCPeerConnection();" ) ,
			"pages/board/app.js:11: warning: " ,
			"any address" ,
		) ,
		(
			( "pages/board/css/style.css" , "\np { background: url( 'https://d.com/a' ) }" ) ,
			"pages/board/css/style.css:2: warning: " ,
			"Add d.com" ,
		) ,
		// What does not work in the locked frame.
		(
			( "+pages/board/app.js" , "`${ localStorage.a }`;" ) ,
			"pages/board/app.js:11: warning: localStorage" ,
			"in a doc" ,
		) ,
		(
			( "+pages/board/app.js" , "document.cookie = 1;" ) ,
			"pages/board/app.js:11: warning: cookie" ,
			"no cookies" ,
		) ,
		(
			( "+pages/board/app.js" , "navigator.serviceWorker.register( a );" ) ,
			"pages/board/app.js:11: warning: serviceWorker" ,
			"Leave it out" ,
		) ,
		// Lists that do not match the code.
		(
			( "+pages/board/app.js" , "host.call( 'lambdas/other' );" ) ,
			"pages/board/app.js:11: warning: " ,
			"calls lambdas/other" ,
		) ,
		(
			( "+pages/board/app.js" , "host.docs.get( 'other' , id );" ) ,
			"pages/board/app.js:11: warning: " ,
			"Add other: read" ,
		) ,
		(
			( "+pages/board/app.js" , "host.docs.addToList( 'reports' , id );" ) ,
			"pages/board/app.js:11: warning: " ,
			"can only read" ,
		) ,
		(
			(
				"+pages/board/app.js" ,
				"a( { verb: 'docs.set' , input: { collection: 'reports' } } );" ,
			) ,
			"pages/board/app.js:11: warning: " ,
			"can only read" ,
		) ,
		(
			( "+lambdas/sort/main" , "a = { \"collection\": \"other\" }" ) ,
			"lambdas/sort/main:4: warning: " ,
			"Add other: read" ,
		) ,
		(
			( "+lambdas/sort/main" , "a = { \"lambda\": \"lambdas/other\" }" ) ,
			"lambdas/sort/main:4: warning: " ,
			"calls lambdas/other" ,
		) ,
		(
			( "shared/dates/dates.sh" , "\n{ \"collection\": \"other\" }" ) ,
			"shared/dates/dates.sh:2: warning: " ,
			"Add other: read" ,
		) ,
		// What keeps someone from using it.
		(
			( "+pages/board/index.html" , "<button><i class=x></i>\n</button>" ) ,
			"pages/board/index.html:9: warning: this button has no name" ,
			"aria-label" ,
		) ,
		(
			( "+pages/board/index.html" , "<label>A</label><input type=text>" ) ,
			"pages/board/index.html:9: warning: this field has no name" ,
			"host-field" ,
		) ,
		(
			( "+pages/board/index.html" , "<img src=data:,>" ) ,
			"pages/board/index.html:9: warning: this picture has no name" ,
			"alt" ,
		) ,
		(
			( "+pages/board/index.html" , "<html>" ) ,
			"pages/board/index.html:9: warning: the page does not say its language" ,
			"lang" ,
		) ,
		(
			(
				"+pages/board/index.html" ,
				"<meta name=viewport content='width=device-width, maximum-scale=1.0'>" ,
			) ,
			"pages/board/index.html:9: warning: this keeps people from zooming" ,
			"maximum-scale" ,
		) ,
		(
			( "+pages/board/index.html" , "<meta name=viewport content='user-scalable=no'>" ) ,
			"pages/board/index.html:9: warning: this keeps people from zooming" ,
			"user-scalable" ,
		) ,
		// Texts.
		(
			( "+pages/board/app.js" , "host.text( 'none' );" ) ,
			"pages/board/app.js:11: warning: " ,
			"no text none" ,
		) ,
		(
			( "+pages/board/index.html" , "<p data-i18n=none>" ) ,
			"pages/board/index.html:9: warning: " ,
			"no text none" ,
		) ,
		// What Claude, the host and a schedule get to see.
		(
			( "lambdas/sort/config.yaml" , "collections: {cards: write}\ninput: {type: object}\n" ) ,
			"lambdas/sort: warning: Claude" ,
			"Add a description to" ,
		) ,
		(
			(
				"+pages/board/app.js" ,
				"host.notify( { title: 'Due' , text: `${ doc.data.title } (now)` } );" ,
			) ,
			"pages/board/app.js:11: warning: " ,
			"Give plain too" ,
		) ,
		(
			( "+pages/board/app.js" , "host.notify( { title , link: '/a' } );" ) ,
			"pages/board/app.js:11: warning: " ,
			"Give plain too" ,
		) ,
		(
			(
				"+pages/board/app.js" ,
				"host.schedules.save( { name: 'a' , lambda: 'lambdas/sort' , cron: '0 9 * * *' } );" ,
			) ,
			"pages/board/app.js:11: warning: " ,
			"opens no end-to-end docs" ,
		) ,
		// Other people.
		(
			( "+pages/board/app.js" , "host.share( \"cards\" , id );" ) ,
			"pages/board/app.js:11: warning: " ,
			"never looks whether the person can change" ,
		) ,
		(
			( "+pages/board/index.html" , "<host-share collection=cards></host-share>" ) ,
			"pages/board/index.html:9: warning: " ,
			"never looks whether the person can change" ,
		) ,
		(
			(
				"+pages/board/app.js" ,
				"const { can } = await host.docs.access( \"cards\" , id );\nhost.groups.create( name );" ,
			) ,
			"pages/board/app.js:12: warning: " ,
			"saves no doc in it" ,
		) ,
	];
	for ( ( path , text ) , start , says ) in cases {
		let repo = Repo::good();
		match path.strip_prefix( '+' ) {
			Some( path ) => repo.add( path , text ) ,
			None => repo.write( path , text ) ,
		}
		let ( is_good , said ) = repo.check();
		let lines: Vec<_> = said
			.lines()
			.filter( |line| line.contains( ": error: " ) || line.contains( ": warning: " ) )
			.collect();
		assert!(
			lines.len() == 1 && lines[ 0 ].starts_with( start ) && lines[ 0 ].contains( says ) ,
			"{path} {text}: {said}"
		);
		assert_eq!( is_good , !start.contains( "error" ) , "{path} {text}: {said}" );
		assert!( !said.contains( REPO ) , "{said}" );
	}
}

#[ test ]
fn pages_for_several_people() {
	for text in [
		// Some that look at the rights, and a group that is used.
		"if ( doc.can === \"read\" ) hide();\nhost.share( \"cards\" , id );" ,
		"if ( host.link ) hide();\nconst { id: group } = await host.groups.create( name );\n\
		 host.docs.create( \"cards\" , {} , { group } );" ,
		"if ( error.code === \"read_only\" ) say();\nawait host.groups.create( name );\n\
		 host.docs.putInGroup( \"cards\" , ids , made );" ,
		"// host.share( \"cards\" )\nsay( \"host.groups.create( name )\" );" ,
	] {
		let repo = Repo::good();
		repo.add( "pages/board/app.js" , text );
		let ( is_good , said ) = repo.check();
		assert!( is_good && !said.contains( ": warning: " ) , "{text}: {said}" );
	}
}

#[ test ]
fn what_runs_later_and_what_is_told() {
	for text in [
		"host.notify( { title: 'Due' , text: host.text( \"board.add\" ) , link: `/card/${ id }` } );" ,
		"host.notify( { title: doc.data.title , plain: host.text( \"board.add\" ) } );" ,
		"host.schedules.save( { name: `a:${ id }` , lambda: 'lambdas/sort' , at , input: { id } } );" ,
		"host.schedules.save( { name , lambda: 'lambdas/sort' , cron , collections: { cards: \"add\" } } );" ,
		"host.schedules.save( plan );" ,
		"say( \"host.notify( { title } )\" );" ,
	] {
		let repo = Repo::good();
		repo.add( "pages/board/app.js" , text );
		let ( is_good , said ) = repo.check();
		assert!( is_good && !said.contains( ": warning: " ) , "{text}: {said}" );
	}
}

#[ test ]
fn names_that_are_there() {
	let repo = Repo::good();
	let before = repo.check().1;
	repo.add( "pages/board/app.js" , "document.getElementById( 'late' ).ariaLabel = 'a';" );
	repo.add(
		"pages/board/index.html" ,
		"<button>Go</button><button aria-label=Go></button><button id=late></button>\n\
		 <button><img src=data:, alt=Go></button><label>A <input></label>\n\
		 <label for=b>B</label><select id=b></select><input type=hidden>\n\
		 <host-field><label>C</label><textarea></textarea></host-field>\n\
		 <template><button></button><input></template><img alt='' src=data:,>\n\
		 <meta name=viewport content='width=device-width, maximum-scale=5'>\n" ,
	);
	assert_eq!( repo.check().1 , before );
}

#[ test ]
fn a_page_that_lists_a_missing_lambda() {
	let repo = Repo::good();
	repo.write( "pages/board/config.yaml" , "collections: {cards: write, reports: read}\n# lambdas/none\nlambdas: [lambdas/sort, lambdas/none]\nallowed_hosts: [pictures.example.com]\nguide: guide.md\n" );
	let ( is_good , said ) = repo.check();
	assert!(
		!is_good
			&& said.starts_with(
				"pages/board/config.yaml:3: error: there is no lambda lambdas/none"
			) ,
		"{said}"
	);
}

#[ test ]
fn names_in_other_repos() {
	let repo = Repo::good();
	repo.add( "lambdas/sort/config.yaml" , "lambdas: [mail/lambdas/send]\n" );
	repo.write( "lambdas/late/main" , "" );
	repo.write( "lambdas/late/config.yaml" , "alias: lambdas/last\nshared: [tools/shared/dates]\n" );
	let ( is_good , said ) = repo.check();
	assert!( is_good , "{said}" );
	assert!( said.contains( "not checked: mail/lambdas/send, which lambdas/sort calls" ) , "{said}" );
	assert!( said.contains( "not checked: tools/shared/dates, which lambdas/late uses" ) , "{said}" );
	// The other name of one in this repo is known, and its usual one is not the name any more.
	repo.write(
		"lambdas/sort/config.yaml" ,
		"collections: {cards: write}\nlambdas:\n  - lambdas/last\n  - lambdas/late\n" ,
	);
	let ( is_good , said ) = repo.check();
	assert!( is_good && !said.contains( "mail/lambdas/late, which" ) , "{said}" );
	assert!(
		said.contains(
			"lambdas/sort/config.yaml:4: warning: lambdas/late has the name lambdas/last now"
		) ,
		"{said}"
	);
	repo.write( "lambdas/twin/main" , "" );
	repo.write( "lambdas/twin/config.yaml" , "\nalias: lambdas/last\n" );
	let said = repo.check().1;
	assert!(
		said.contains( "lambdas/twin/config.yaml:2: warning: lambdas/late has the name" ) ,
		"{said}"
	);
}

#[ test ]
fn what_git_leaves_out() {
	let repo = Repo::good();
	repo.write( ".gitignore" , "*.log\nconfig.yaml\n!/lambdas/*/config.yaml\nbig/\n" );
	repo.write( "lambdas/sort/big/a.log" , "" );
	fs::File::create( repo.0.path().join( "lambdas/sort/big/b" ) )
		.unwrap()
		.set_len( 300_000_000 )
		.unwrap();
	let ( is_good , said ) = repo.check();
	assert!( is_good , "{said}" );
	let want =
		"pages/board/config.yaml: warning: Git leaves it out because of line 2 of .gitignore";
	assert!(
		said.contains( want ) && said.contains( "pages/board: warning: it has no config.yaml" ) ,
		"{said}"
	);
	assert!( !said.contains( "lambdas/sort:" ) && !said.contains( "lambdas/sort/" ) , "{said}" );
	// A file that is in a commit already is not left out.
	repo.git( &[ "add" , "--force" , "pages" ] );
	assert!( !repo.check().1.contains( "Git leaves it out" ) );
	repo.write( ".gitignore" , "main\nbig/\n" );
	let ( is_good , said ) = repo.check();
	assert!( !is_good && said.contains( "lambdas/sort: error: it has no main" ) , "{said}" );
}

#[ test ]
fn repos_in_the_repo() {
	let repo = Repo::good();
	repo.write( "pages/other/index.html" , "" );
	repo.git( &[ "init" , "--quiet" , "pages/other" ] );
	repo.git( &[ "init" , "--quiet" , "lambdas/sort/deep" ] );
	repo.write( "lambdas/sort/deep/a" , "" );
	let ( is_good , said ) = repo.check();
	assert!( !is_good && said.contains( "pages/other: error: it is a submodule" ) , "{said}" );
	assert!( said.contains( "lambdas/sort: error: deep is a submodule" ) , "{said}" );
}

#[ test ]
fn a_pin() {
	let repo = Repo::good();
	repo.write( "lambdas/sort/main.js" , "" );
	repo.git( &[ "add" , "--all" ] );
	repo.git( &[ "commit" , "--quiet" , "--message=broken" ] );
	let broken = repo.git( &[ "rev-parse" , "HEAD" ] );
	fs::remove_file( repo.0.path().join( "lambdas/sort/main.js" ) ).unwrap();
	repo.git( &[ "commit" , "--quiet" , "--all" , "--message=good" ] );
	let good = repo.git( &[ "rev-parse" , "HEAD" ] );
	let config = "collections: {cards: write}\nshared: [shared/dates]\npin: ";
	for ( pin , says ) in [
		( &good[ ..10 ] , "" ) ,
		(
			&broken[ ..10 ] ,
			"lambdas/sort/config.yaml:3: error: in the commit of its pin: it has more than one" ,
		) ,
		(
			"0123456789" ,
			"lambdas/sort/config.yaml:3: error: its pin does not work: there is no commit" ,
		) ,
	] {
		repo.write( "lambdas/sort/config.yaml" , &format!( "{config}\"{pin}\"\n" ) );
		let ( is_good , said ) = repo.check();
		assert!( is_good == says.is_empty() && said.contains( says ) , "{pin}: {said}" );
	}
}

#[ test ]
fn no_repo_at_all() {
	let folder = TempDir::new().unwrap();
	let mut out = Vec::new();
	assert!( run( &folder.path().join( "none" ) , false , None , &mut out ).is_err() );
	assert!( run( folder.path() , false , None , &mut out ).is_err() );
	let said = String::from_utf8( out ).unwrap();
	assert!(
		said.contains( ".: error: it has no pages" )
			&& said.contains( "not checked: what .gitignore" ) ,
		"{said}"
	);
	fs::create_dir_all( folder.path().join( "pages" ) ).unwrap();
	symlink( "/tmp" , folder.path().join( "pages/a" ) ).unwrap();
	assert_eq!( refused( folder.path() ) , BTreeSet::from( [ "pages/a".to_owned() ] ) );
}

#[ test ]
fn pages_that_are_too_large_together() {
	let repo = Repo::good();
	for at in 0..5 {
		repo.write( &format!( "pages/p{at}/index.html" ) , "<p>" );
		repo.write( &format!( "pages/p{at}/large.txt" ) , &"a".repeat( 45_000_000 ) );
	}
	let ( is_good , said ) = repo.check();
	assert!(
		!is_good
			&& said.contains( "pages/p4: error: the pages of its repo are larger than 200 MB" ) ,
		"{said}"
	);
	assert!( !said.contains( "pages/p3: error" ) , "{said}" );
}
