// A page that tries everything it must not be able to do.
import { callsOf , expect , frameOf , test } from "./fixtures.js";

const open = async ( owner ) => {
     await owner.goto( "/hostile" );
     return frameOf( owner );
};

test( "it cannot read the shell, its storage or its cookies" , async ( { owner } ) => {
     const got = await ( await open( owner ) ).evaluate( () => readShell() );
     expect( new Set( Object.values( got ) ) , JSON.stringify( got ) ).toEqual( new Set( [ "failed" ] ) );
} );

test( "it cannot call the host itself" , async ( { owner , host } ) => {
     const frame = await open( owner );
     const calls = callsOf( owner );
     const got = await frame.evaluate( ( address ) => callHost( address ) , host.address );
     delete got.beacon;
     expect( new Set( Object.values( got ) ) , JSON.stringify( got ) ).toEqual( new Set( [ "failed" ] ) );
     await expect( frame.locator( "h1" ) ).toBeVisible();
     // Whatever the browser tried, the host did nothing with it.
     await owner.goto( "/_host/account" );
     await expect( owner.getByRole( "button" , { name: "Sign out" } ) ).toBeVisible();
     expect( calls.filter( ( call ) => call?.verb !== "session.me" ) ).toEqual( [] );
} );

test( "the shell gives it no key and none of its own verbs" , async ( { owner } ) => {
     const frame = await open( owner );
     expect( await frame.evaluate( () => Object.keys( greeting ).sort() ) ).toEqual( [ "app" , "host" , "instance" , "me" , "text" , "view" ] );
     const calls = callsOf( owner );
     const codes = await frame.evaluate( async () => {
          const verbs = [ "session.new_link" , "session.me" , "session.sign_out" , "session.open_page" , "setup.finish" , "apps.list" , "links.look" , "links.use" , "" , null , {} , "constructor" ];
          const all = await Promise.all( verbs.map( ( verb ) => ask( { verb } ) ) );
          return all.map( ( answer ) => answer.error?.code );
     } );
     expect( new Set( codes ) ).toEqual( new Set( [ "not_allowed" ] ) );
     expect( calls ).toEqual( [] );

     // What it sends besides is dropped, and it reaches only what it lists.
     const answers = await frame.evaluate( () => Promise.all( [
          ask( { verb: "people.me" , key: "a.b.c" , csrf: "abc" , request_id: "abc" , deadline: "2000-01-01T00:00:00Z" } ),
          ask( { verb: "docs.list" , input: { collection: "cards" } } ),
          ask( { verb: "docs.list" , input: "cards" } ),
     ] ) );
     expect( answers.map( ( answer ) => answer.error?.code ?? answer.status ) ).toEqual( [ 200 , "not_listed" , "bad_request" ] );
     for ( const call of calls ) expect( Object.keys( call ).sort() ).toEqual( [ "input" , "key" , "request_id" , "verb" ] );
     expect( calls[ 0 ].key ).not.toBe( "a.b.c" );
     // Messages that are not requests do no harm.
     await frame.evaluate( () => { for ( const odd of [ null , 1 , "a" , {} , { id: "a" } , [] ] ) port.postMessage( odd ); } );
     expect( await frame.evaluate( () => ask( { verb: "people.me" } ).then( ( answer ) => answer.status ) ) ).toBe( 200 );
} );

test( "it cannot send anything to another site" , async ( { owner , other } ) => {
     const frame = await open( owner );
     const got = await frame.evaluate( ( address ) => reachOther( address ) , other.address );
     expect( new Set( Object.values( got ) ) , JSON.stringify( got ) ).toEqual( new Set( [ "failed" ] ) );
     expect( other.hits ).toEqual( [] );
} );

for ( const way of [ "form" , "link" , "tabLink" , "topLink" , "address" , "innerFrame" , "tab" , "top" ] ) {
     test( `it cannot leave its frame by ${way}` , async ( { owner , other , context } ) => {
          const frame = await open( owner );
          // Blocked ones throw or do nothing, and some replace the page while this runs.
          await frame.evaluate( ( [ way , address ] ) => { setTimeout( () => leave[ way ]( address ) ); } , [ way , other.address ] ).catch( () => {} );
          await owner.waitForTimeout( 500 );
          expect( other.hits ).toEqual( [] );
          expect( context.pages() ).toHaveLength( 1 );
          await expect( owner ).toHaveURL( "/hostile" );
          await expect( owner.locator( "#bar" ) ).toBeVisible();
     } );
}

test( "it cannot run a script that is not a file of its own" , async ( { owner } ) => {
     const frame = await open( owner );
     expect( await frame.evaluate( () => [ window.inlineRan ] ) ).toEqual( [ undefined ] );
     expect( await frame.evaluate( () => runInline() ) ).toBe( false );
} );

test( "it cannot load the files of another page" , async ( { owner , host } ) => {
     await owner.goto( "/test" );
     await frameOf( owner );
     const files = ( await owner.locator( "iframe" ).getAttribute( "src" ) ).replace( "index.html" , "" );
     expect( files ).toContain( `${host.address}/_host/files/` );
     const got = await ( await open( owner ) ).evaluate( ( files ) => openFiles( files ) , files );
     expect( new Set( Object.values( got ) ) , JSON.stringify( got ) ).toEqual( new Set( [ "failed" ] ) );
} );

test( "its names and messages are text in the shell" , async ( { owner } ) => {
     const name = "<img src=x id=broken>";
     await owner.goto( "/" );
     await expect( owner.locator( ".shell-app strong" , { hasText: name } ) ).toBeVisible();
     await expect( owner.locator( "#broken" ) ).toHaveCount( 0 );
     const frame = await open( owner );
     await expect( owner.locator( "#bar-app" ) ).toHaveText( name );
     await expect( owner ).toHaveTitle( name );
     await frame.evaluate( () => ask( { verb: "page.go" , input: { view: "/<img src=x id=broken>" } } ) );
     await expect( owner.locator( "#broken" ) ).toHaveCount( 0 );
     await expect( owner ).toHaveURL( "/hostile" );
} );

test( "a page that loads again gets a new channel, and the old one ends" , async ( { owner } ) => {
     const frame = await open( owner );
     const old = await frame.evaluate( async () => {
          const before = port;
          port = null;
          parent.postMessage( { host: "ready" } , "*" );
          while ( !port ) await new Promise( ( resolve ) => setTimeout( resolve , 10 ) );
          const late = new Promise( ( resolve ) => {
               before.onmessage = () => resolve( "answered" );
               before.postMessage( { id: 1 , verb: "people.me" } );
               setTimeout( () => resolve( "closed" ) , 500 );
          } );
          return [ await late , ( await ask( { verb: "people.me" } ) ).status ];
     } );
     expect( old ).toEqual( [ "closed" , 200 ] );
} );

test( "its file is locked at an address of its own too" , async ( { owner } ) => {
     await open( owner );
     await owner.goto( await owner.locator( "iframe" ).getAttribute( "src" ) );
     await expect( owner.getByRole( "heading" , { name: "Hostile" } ) ).toBeVisible();
     const got = await owner.evaluate( () => tryAll( {
          storage: () => localStorage.length,
          cookies: () => document.cookie,
     } ) );
     expect( [ await owner.evaluate( () => self.origin ) , got ] ).toEqual( [ "null" , { storage: "failed" , cookies: "failed" } ] );
} );

test( "another site cannot put the host in a frame" , async ( { owner , host , other } ) => {
     const asked = [];
     owner.on( "request" , ( request ) => asked.push( new URL( request.url() ).pathname ) );
     const loadsShell = () => asked.some( ( path ) => path.startsWith( "/_host/shell/js/" ) );
     for ( const path of [ "/" , "/test" , "/_host/sign-in" ] ) {
          asked.length = 0;
          await owner.goto( `${other.address}/?frame=${host.address}${path}` );
          await owner.waitForTimeout( 300 );
          // The browser gets the page and then does not show it, so none of its scripts load.
          expect( [ asked.includes( path ) , loadsShell() ] , path ).toEqual( [ true , false ] );
     }
     await owner.goto( "/" );
     expect( loadsShell() ).toBe( true );
} );
