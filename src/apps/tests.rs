use std::time::Duration;

use serde_json::{ Value , json };
use tempfile::TempDir;

use super::*;
use crate::config::Repo;
use crate::docs::{ self , Docs };
use crate::encryption::{ HostKeys , Key };
use crate::people;
use crate::store::Database;
use crate::wire::{ Dispatcher , Limits , Registry , Sent };

const HOME: &str = "https://lambda.example.com";
const APP: &str = "name: Todo\npages: {/: test/pages/start, /reports: test/pages/reports}\n";

/// A host that is set up, with one instance called Home, and the browser of its owner.
struct Host {
     people: Arc<People> ,
     apps: Arc<Apps> ,
     dispatcher: Dispatcher ,
     cookie: String ,
     csrf: String ,
}

impl Host {
     /// Opens the host again if the folder has been used. The browser is a new one.
     fn open( folder: &TempDir ) -> Self {
          let keys = HostKeys::new( Key::from_hex( &"07".repeat( 32 ) ).unwrap() );
          let data_dir = folder.path().to_owned();
          let database = Database::open_host( &data_dir , &keys ).unwrap();
          let repo = Path::new( env!( "CARGO_MANIFEST_DIR" ) ).join( "tests/browser/repo" );
          let repos = [ Repo { name: "test".to_owned() , folder: repo } ];
          let pieces = Pieces::read( &repos , &database ).unwrap();
          let settings = people::Settings {
               address: HOME.to_owned() ,
               data_dir: data_dir.clone() ,
               link_lasts: Duration::from_secs( 60 ) ,
          };
          let people = Arc::new( People::open( settings , database , keys ).unwrap() );
          let apps = Arc::new( Apps::open( &data_dir , Arc::clone( &people ) , pieces ).unwrap() );
          let mut registry = Registry::default();
          people.register( &mut registry );
          apps.register( &mut registry );
          let limits = Limits { doc: 1_000_000 , call: 6_000_000 , batch: 500 };
          let settings = docs::Settings { data_dir , disk: 1_000_000_000 , limits };
          Docs::new( settings , Arc::clone( &people ) ).register( &mut registry );
          let dispatcher = Dispatcher::new( registry , people.clone() , HOME );
          let mut host =
               Self { people , apps , dispatcher , cookie: String::new() , csrf: String::new() };
          host.sign_in();
          // It fails if the folder was used before.
          let _ = host.shell( "setup.finish" , &json!( { "name": "Sam" , "instance": "Home" } ) );
          host
     }

     fn send(
          &self ,
          key: Option<&str> ,
          verb: &str ,
          input: &Value ,
     ) -> ( String , Result<Value , String> ) {
          let body = json!( { "verb": verb , "input": input , "csrf": self.csrf , "key": key } );
          let envelope = self.dispatcher.answer( Sent {
               body: body.to_string().into() ,
               origin: Some( HOME.to_owned() ) ,
               cookie: self.cookie.clone() ,
               ..Sent::default()
          } );
          let outcome = envelope.outcome.map_err( |failure| failure.code.into_owned() );
          let outcome = outcome.map( |result| serde_json::from_str( &result.to_string() ).unwrap() );
          ( envelope.set_cookie.unwrap_or_default() , outcome )
     }

     fn sign_in( &mut self ) {
          let address = self.people.owner_link().unwrap().address;
          let link = address.split_once( "#link=" ).unwrap().1;
          self.cookie = self.send( None , "links.use" , &json!( { "link": link } ) ).0;
          let me = self.shell( "session.me" , &json!( {} ) ).unwrap();
          me[ "csrf" ].as_str().unwrap().clone_into( &mut self.csrf );
     }

     fn shell( &self , verb: &str , input: &Value ) -> Result<Value , String> {
          self.send( None , verb , input ).1
     }

     fn page( &self , key: &str , verb: &str , input: &Value ) -> Result<Value , String> {
          self.send( Some( key ) , verb , input ).1
     }

     fn open_path( &self , path: &str ) -> Result<Value , String> {
          self.shell( "session.open_page" , &json!( { "path": path } ) )
     }

     fn key( &self , path: &str ) -> String {
          self.open_path( path ).unwrap()[ "key" ].as_str().unwrap().to_owned()
     }

     fn add( &self , text: &str ) -> Result<Added , String> {
          self.apps.add( text ).unwrap().map_err( |problems| lines( &problems ) )
     }
}

fn code( outcome: Result<Value , String> ) -> String {
     outcome.map_or_else( |code| code , |_| String::new() )
}

#[ test ]
fn adding_and_replacing_an_app() {
     let folder = TempDir::new().unwrap();
     let host = Host::open( &folder );
     let added = host.add( APP ).unwrap();
     let want = Added {
          name: "Todo".to_owned() ,
          slug: "todo".to_owned() ,
          replaced: false ,
          collections: [ "home/cards" , "home/notes" , "home/reports" ].map( str::to_owned ).into() ,
     };
     assert_eq!( added , want );
     let files = || {
          let entries = fs::read_dir( folder.path().join( "apps" ) ).unwrap();
          entries.map( |entry| entry.unwrap().path().join( "config.yaml" ) ).collect::<Vec<_>>()
     };
     let [ file ] = files().try_into().unwrap();
     assert_eq!( fs::read_to_string( &file ).unwrap() , format!( "{APP}instances: [home]\n" ) );

     let text = "name: My list\nslug: todo\ncolor: '#3478f6'\ndescription: For us\n\
                    pages: {/a: test/pages/start}\ninstances: [home]";
     let again = host.add( text ).unwrap();
     assert!( again.replaced && again.collections.is_empty() );
     assert_eq!( ( files() , fs::read_to_string( &file ).unwrap() ) , ( vec![ file.clone() ] , text.into() ) );
     host.add( "name: Another\nlisted: false\npages: {/: test/pages/start}" ).unwrap();
     host.add( "name: a third\nicon: check\npages: {/: test/pages/start}" ).unwrap();

     let items = json!( { "items": [
          { "name": "a third" , "slug": "a-third" , "icon": "check" , "color": null , "description": null } ,
          { "name": "My list" , "slug": "todo" , "icon": null , "color": "#3478f6" , "description": "For us" } ,
     ] } );
     let none = json!( {} );
     assert_eq!( host.shell( "apps.list" , &none ).unwrap() , items );
     assert_eq!( host.open_path( "/todo/a/b" ).unwrap()[ "view" ] , "/b" );
     assert_eq!( code( host.open_path( "/todo" ) ) , "not_found" );
     // Not listed, but whoever knows the address can open it.
     assert_eq!( code( host.open_path( "/another" ) ) , "" );

     drop( host );
     let host = Host::open( &folder );
     assert_eq!( host.shell( "apps.list" , &none ).unwrap() , items );

     // One that no longer opens is left out, and adding it again mends it.
     drop( host );
     fs::write( &file , "name: My list\nslug: todo\npages: {/: test/pages/gone}" ).unwrap();
     let host = Host::open( &folder );
     assert_eq!( code( host.open_path( "/todo" ) ) , "not_found" );
     assert_eq!( code( host.open_path( "/another" ) ) , "" );
     assert!( host.add( APP ).unwrap().replaced );
     assert_eq!( ( code( host.open_path( "/todo" ) ) , files().len() ) , ( String::new() , 3 ) );

     // Two files changed by hand to one slug: the host still starts.
     drop( host );
     fs::write( &file , "name: a third\npages: {/: test/pages/start}\ninstances: [home]" ).unwrap();
     let host = Host::open( &folder );
     assert_eq!( host.shell( "apps.list" , &none ).unwrap()[ "items" ].as_array().unwrap().len() , 1 );
}

#[ test ]
fn every_mistake_in_an_app_names_its_line() {
     let folder = TempDir::new().unwrap();
     let host = Host::open( &folder );
     let page = "pages: {/: test/pages/start}";
     for ( text , says ) in [
          ( "" , "name must be a name" ) ,
          ( "name: [" , "line 2: " ) ,
          ( "name: A" , "pages must have at least one page" ) ,
          ( "name: A\npages: {}" , "line 2: pages must have at least one page" ) ,
          ( "name: A\npages: test/pages/start" , "line 2: pages must have keys" ) ,
          ( "name: A\npages:\n  /: start" , "line 3: pages./ is wrong: \"start\" is not a name" ) ,
          ( "name: A\npages:\n  /: pages/start" , "line 3: pages./ is wrong: \"pages/start\"" ) ,
          ( "name: A\npages:\n  /: test/pages/none" , "line 3: pages./ is wrong: there is no test/" ) ,
          ( "name: A\npages:\n  /: test/lambdas/a" , "line 3: pages./ is wrong: \"test/lambdas/a\"" ) ,
          ( "name: A\npages:\n  a: test/pages/start" , "line 3: pages.a must start with a /" ) ,
          ( "name: A\npages:\n  /~a: test/pages/start" , "line 3: pages./~a must not start with /~" ) ,
          ( "name: A\npages:\n  /a/: test/pages/start" , "line 3: pages./a/ must not end with a /" ) ,
          (
               "name: A\npages:\n  /a: test/pages/start\n  /a: test/pages/start" ,
               "line 4: /a is there twice" ,
          ) ,
          ( &format!( "{page}\nname: ''" ) , "line 2: name must be a name" ) ,
          ( &format!( "{page}\nname: 李雷" ) , "slug is missing, and none can be made" ) ,
          ( &format!( "{page}\nname: A\nslug: My App" ) , "line 3: slug can have only" ) ,
          ( &format!( "{page}\nname: A\nslug:" ) , "line 3: slug can have only" ) ,
          ( &format!( "{page}\nname: A\nicon: a b" ) , "line 3: icon must be the name of an icon" ) ,
          ( &format!( "{page}\nname: A\ncolor: #3478f6" ) , "line 3: color must be a color in quotes" ) ,
          ( &format!( "{page}\nname: A\ncolor: red" ) , "line 3: color must be a color in quotes" ) ,
          ( &format!( "{page}\nname: A\nlisted: maybe" ) , "line 3: listed must be true or false" ) ,
          ( &format!( "{page}\nname: A\noffline: read" ) , "line 3: offline is not supported yet" ) ,
          ( &format!( "{page}\nname: A\nlinks: []" ) , "line 3: links is not supported yet" ) ,
          ( &format!( "{page}\nname: A\ninstances: []" ) , "line 3: instances must name at least one" ) ,
          ( &format!( "{page}\nname: A\ninstances:" ) , "line 3: instances must name at least one" ) ,
          ( &format!( "{page}\nname: A\ninstances:\n- lab" ) , "line 4: there is no instance" ) ,
          ( &format!( "{page}\nname: A\ninstances:\n- home\n- home" ) , "line 5: the instance home is" ) ,
          (
               &format!( "{page}\nname: A\nlambdas:\n- test/lambdas/a" ) ,
               "line 4: there is no test/lambdas/a" ,
          ) ,
          (
               &format!( "{page}\nname: A\nlambdas:\n- lambdas/a" ) ,
               "line 4: \"lambdas/a\" is not a name" ,
          ) ,
          // The instance cannot be added at the end of this one.
          ( "{name: A, pages: {/: test/pages/start}}" , "line 2: " ) ,
     ] {
          let problems = host.add( text ).unwrap_err();
          assert!( problems.contains( says ) , "{text}: {problems}" );
     }
     assert!( !folder.path().join( "apps" ).exists() );
     assert_eq!( host.shell( "apps.list" , &json!( {} ) ).unwrap() , json!( { "items": [] } ) );
}

#[ test ]
fn an_app_needs_an_instance() {
     let folder = TempDir::new().unwrap();
     let keys = HostKeys::new( Key::random() );
     let database = Database::open_host( folder.path() , &keys ).unwrap();
     let pieces = Pieces::read( &[] , &database ).unwrap();
     let settings = people::Settings {
          address: HOME.to_owned() ,
          data_dir: folder.path().to_owned() ,
          link_lasts: Duration::from_secs( 60 ) ,
     };
     let people = Arc::new( People::open( settings , database , keys ).unwrap() );
     let apps = Apps::open( folder.path() , people , pieces ).unwrap();
     let problems = apps.add( APP ).unwrap().unwrap_err();
     assert!( lines( &problems ).contains( "Finish setup first" ) );
}

#[ test ]
fn opening_a_page() {
     let folder = TempDir::new().unwrap();
     let host = Host::open( &folder );
     host.add( APP ).unwrap();
     let input = json!( { "path": "/todo/card/k7/" , "time_zone": "america/los_angeles" } );
     let opened = host.shell( "session.open_page" , &input ).unwrap();
     let home = host.people.instance_names()[ "home" ];
     assert_eq!( opened[ "app" ] , json!( { "name": "Todo" , "slug": "todo" , "icon": null } ) );
     let instance = json!( { "id": home.to_string() , "name": "Home" , "short_name": "home" } );
     assert_eq!( opened[ "instance" ] , instance );
     let parts = [ "base" , "page" , "view" ].map( |name| opened[ name ].as_str().unwrap() );
     assert_eq!( parts , [ "/todo" , "/" , "/card/k7" ] );
     assert_eq!( opened[ "text" ] , json!( { "title": "Start" , "board.add": "Add a card" } ) );
     assert_eq!( opened[ "me" ][ "time_zone" ] , "America/Los_Angeles" );
     let key = opened[ "key" ].as_str().unwrap();
     assert!( key.starts_with( &format!( "{home}." ) ) );

     // The page sees the same person as the shell.
     let mut me = opened[ "me" ].clone();
     me[ "instance" ] = instance;
     assert_eq!( host.page( key , "people.me" , &json!( {} ) ).unwrap() , me );
     // A wrong time zone changes nothing, and nor does none.
     for zone in [ json!( "Mars/Base" ) , json!( "" ) , json!( null ) ] {
          let input = json!( { "path": "/todo" , "time_zone": zone } );
          let opened = host.shell( "session.open_page" , &input ).unwrap();
          assert_eq!( opened[ "me" ][ "time_zone" ] , "America/Los_Angeles" );
     }

     // The files keep their address, and every opening has a key of its own.
     let again = host.open_path( "/todo/~home/reports" ).unwrap();
     assert_eq!( ( &again[ "base" ] , &again[ "page" ] ) , ( &json!( "/todo" ) , &json!( "/reports" ) ) );
     assert_ne!( again[ "files" ] , opened[ "files" ] );
     let same = host.open_path( "/todo" ).unwrap();
     assert_eq!( same[ "files" ] , opened[ "files" ] );
     assert_ne!( same[ "key" ] , opened[ "key" ] );

     for path in [ "/" , "" , "/none" , "/Todo" , "/todo/~lab" , "/todo/~" , "/todo/%61" , "/todo//a" ] {
          assert_eq!( code( host.open_path( path ) ) , "not_found" , "{path}" );
     }
}

/// The instance is there, but the owner has no account in it, as another person's
/// would be.
#[ test ]
fn an_app_in_an_instance_without_an_account() {
     let folder = TempDir::new().unwrap();
     let host = Host::open( &folder );
     let other = host.people.add_test_instance();
     assert_eq!( other.short_name , "test" );
     host.add( &format!( "{APP}instances: [test]\n" ) ).unwrap();
     let refused = host.send( None , "session.open_page" , &json!( { "path": "/todo" } ) ).1;
     assert_eq!( code( refused ) , "not_found" );
     assert_eq!( host.shell( "apps.list" , &json!( {} ) ).unwrap() , json!( { "items": [] } ) );

     // Now it is second, so its own address leads nowhere and the plain one works.
     host.add( &format!( "{APP}instances: [home, test]\n" ) ).unwrap();
     assert_eq!( code( host.open_path( "/todo" ) ) , "" );
     assert_eq!( code( host.open_path( "/todo/~test" ) ) , "not_found" );
     // And the other way round, the one that is named keeps its name.
     host.add( &format!( "{APP}instances: [test, home]\n" ) ).unwrap();
     assert_eq!( code( host.open_path( "/todo" ) ) , "not_found" );
     assert_eq!( host.open_path( "/todo/~home/reports/a" ).unwrap()[ "base" ] , "/todo/~home" );
}

#[ test ]
fn a_key_reaches_what_its_page_lists() {
     let folder = TempDir::new().unwrap();
     let host = Host::open( &folder );
     host.add( APP ).unwrap();
     let ( start , reports ) = ( host.key( "/todo" ) , host.key( "/todo/reports" ) );
     for ( key , collection , may_read , may_write ) in [
          ( &start , "cards" , "" , "" ) ,
          ( &start , "reports" , "" , "not_allowed" ) ,
          ( &start , "other" , "not_listed" , "not_listed" ) ,
          ( &reports , "cards" , "not_listed" , "not_listed" ) ,
          ( &reports , "reports" , "" , "" ) ,
     ] {
          let list = host.page( key , "docs.list" , &json!( { "collection": collection } ) );
          assert_eq!( code( list ) , may_read , "{collection}" );
          let new = json!( { "collection": collection , "data": {} } );
          assert_eq!( code( host.page( key , "docs.create" , &new ) ) , may_write , "{collection}" );
     }
     for verb in [ "session.me" , "session.open_page" , "apps.list" , "session.new_link" ] {
          assert_eq!( code( host.page( &start , verb , &json!( { "path": "/todo" } ) ) ) , "not_allowed" );
     }
     // Without a key, the cookie does not reach what is for pages.
     assert_eq!( code( host.shell( "people.me" , &json!( {} ) ) ) , "not_signed_in" );
}

#[ test ]
fn keys_and_files_end_with_the_session() {
     let folder = TempDir::new().unwrap();
     let mut host = Host::open( &folder );
     host.add( APP ).unwrap();
     let none = json!( {} );
     let open = |host: &Host| {
          let opened = host.open_path( "/todo" ).unwrap();
          let secret = opened[ "files" ].as_str().unwrap().split( '/' ).nth( 3 ).unwrap().to_owned();
          assert!( host.apps.page_of_secret( &secret ).unwrap().is_some() );
          let key = opened[ "key" ].as_str().unwrap().to_owned();
          host.page( &key , "people.me" , &none ).unwrap();
          ( key , secret )
     };
     let ended = |host: &Host , ( key , secret ): &( String , String )| {
          assert_eq!( code( host.page( key , "people.me" , &none ) ) , "key_expired" );
          assert_eq!( host.apps.page_of_secret( secret ).unwrap() , None );
     };

     // Signing in again in the same browser ends the session before.
     let first = open( &host );
     host.sign_in();
     ended( &host , &first );
     let second = open( &host );
     host.shell( "session.sign_out" , &none ).unwrap();
     ended( &host , &second );

     // An app that is replaced takes the files of its old page along.
     host.cookie.clear();
     host.sign_in();
     let third = open( &host );
     host.add( "name: Todo\npages: {/: test/pages/reports}" ).unwrap();
     assert_eq!( host.apps.page_of_secret( &third.1 ).unwrap() , None );
     // A restart ends the keys, but not the session.
     let fourth = host.key( "/todo" );
     let cookie = host.cookie.clone();
     drop( host );
     let mut host = Host::open( &folder );
     host.cookie = cookie;
     assert_eq!( code( host.page( &fourth , "people.me" , &none ) ) , "key_expired" );
     assert_eq!( code( host.open_path( "/todo" ) ) , "" );
}
