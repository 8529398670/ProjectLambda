// The shell, and a page that behaves.
import { callsOf , expect , frameOf , test } from "./fixtures.js";

const viewIn = ( page ) => page.frameLocator( "#frame-place iframe" ).locator( "#view" );

test( "home shows the apps, and one opens and closes without loading the shell again" , async ( { owner } ) => {
     await owner.goto( "/" );
     await owner.evaluate( () => { window.sameShell = true; } );
     await owner.getByRole( "link" , { name: "Test" , exact: true } ).click();
     await frameOf( owner );
     await expect( owner ).toHaveURL( "/test" );
     await expect( owner ).toHaveTitle( "Test" );
     await expect( owner.locator( "#bar-app" ) ).toHaveText( "Test" );
     await expect( owner.locator( "#bar-name" ) ).toHaveText( "Sam" );
     await owner.getByRole( "link" , { name: "Home" } ).click();
     await expect( owner.locator( "#home-apps" ) ).toBeVisible();
     await expect( owner.locator( "iframe" ) ).toHaveCount( 0 );
     await expect( owner ).toHaveTitle( "Lambda" );
     await owner.goBack();
     await frameOf( owner );
     expect( await owner.evaluate( () => window.sameShell ) ).toBe( true );
} );

test( "keys go to the page that was opened" , async ( { owner } ) => {
     await owner.goto( "/" );
     await owner.getByRole( "link" , { name: "Test" , exact: true } ).click();
     await expect.poll( () => owner.evaluate( () => document.activeElement.tagName ) ).toBe( "IFRAME" );
} );

test( "a page calls a lambda" , async ( { owner } ) => {
     await owner.goto( "/test" );
     const frame = await frameOf( owner );
     const calls = callsOf( owner );
     const got = await frame.evaluate( async () => {
          const own = JSON.stringify( { error: { code: "key_expired" , message: "Later." , status: 409 , details: { tries: 3 } } } );
          const create = { verb: "docs.create" , input: { collection: "cards" , id: "by-lambda" , data: { title: "Milk" } } };
          const echoed = await host.call( "lambdas/echo" , { list: "todo" } );
          const nothing = await host.call( "lambdas/echo" );
          const wrote = await host.call( "lambdas/docs" , { requests: [ create ] } );
          const card = await host.docs.get( "cards" , "by-lambda" );
          await host.docs.delete( "cards" , "by-lambda" );
          const failed = await host.call( "lambdas/play" , { stdout: own } ).catch( ( error ) => error );
          const notListed = await host.call( "lambdas/not-listed" ).catch( ( error ) => error );
          return {
               inputs: [ echoed.input , nothing.input ],
               caller: echoed.context.caller.name,
               wrote: wrote.answers[ 0 ].status,
               card: card.data,
               failed: [ failed.status , failed.code , failed.source , failed.message , failed.details.tries ],
               notListed: notListed.code,
          };
     } );
     expect( got ).toEqual( {
          inputs: [ { list: "todo" } , {} ],
          caller: "Sam",
          wrote: 200,
          card: { title: "Milk" },
          failed: [ 409 , "key_expired" , "lambda" , "Later." , 3 ],
          notListed: "not_listed",
     } );
     // The code is one of the host's too, but the lambda did run, and only once.
     expect( calls.filter( ( call ) => call.input.lambda === "lambdas/play" ) ).toHaveLength( 1 );
} );

test( "a page loads all it needs and saves a doc" , async ( { owner } ) => {
     const problems = [];
     owner.on( "console" , ( message ) => { if ( message.type() === "error" ) problems.push( message.text() ); } );
     owner.on( "pageerror" , ( error ) => problems.push( error.message ) );
     await owner.goto( "/test" );
     const frame = await frameOf( owner );
     await expect( frame.locator( "h1" ) ).toHaveText( "Start" );
     await expect( frame.locator( "#no-text" ) ).toBeHidden();
     const seen = await frame.evaluate( async () => {
          await document.fonts.load( "16px bootstrap-icons" );
          return {
               ownStyle: getComputedStyle( document.querySelector( "h1" ) ).fontSize,
               hostStyle: getComputedStyle( document.documentElement ).getPropertyValue( "--host-accent" ),
               icons: document.fonts.check( "16px bootstrap-icons" ),
               picture: document.getElementById( "picture" ).naturalWidth,
               me: host.me.name,
               role: host.me.role,
               instance: host.instance.short_name,
               app: host.app.slug,
          };
     } );
     expect( seen ).toEqual( { ownStyle: "24px" , hostStyle: "#1f5fd6" , icons: true , picture: 30 , me: "Sam" , role: "owner" , instance: "home" , app: "test" } );

     const docs = await frame.evaluate( async () => {
          const id = "k" + Date.now();
          const made = await host.docs.create( "cards" , { title: "Milk" } , { id } );
          await host.docs.set( "cards" , id , { done: true } , { base_revision: made.revision } );
          const conflict = await host.docs.set( "cards" , id , {} , { base_revision: 1 } ).catch( ( error ) => error );
          const read = await host.docs.get( "cards" , id );
          const many = await host.docs.get( "cards" , [ id , "not-there" ] );
          const [ added ] = await host.docs.batch( [ { verb: "docs.create" , input: { collection: "cards" , data: {} } } ] );
          const listed = await host.docs.list( "cards" );
          await host.docs.remove( "cards" , id , [ "done" ] );
          await host.docs.replace( "cards" , id , { title: "Bread" } );
          await host.docs.delete( "cards" , id );
          const gone = await host.docs.get( "cards" , id ).catch( ( error ) => error );
          const notListed = await host.docs.list( "boards" ).catch( ( error ) => error );
          const readOnly = await host.docs.create( "reports" , {} ).catch( ( error ) => error );
          const notJson = await host.docs.create( "cards" , { size: 1n } ).catch( ( error ) => error );
          const notSent = await host.docs.create( "cards" , { run() {} } ).catch( ( error ) => error );
          const described = await host.send( "host.describe" );
          return {
               data: read.data,
               conflict: [ conflict.status , conflict.code , conflict.details.revision , conflict instanceof host.Error ],
               many: [ many.items.length , many.missing ],
               listed: [ id , added.id ].every( ( one ) => listed.some( ( doc ) => doc.id === one ) ),
               codes: [ gone , notListed , readOnly , notJson , notSent ].map( ( error ) => error.code ),
               describes: described.verbs.includes( "docs.set" ),
          };
     } );
     expect( docs ).toEqual( {
          data: { title: "Milk" , done: true },
          conflict: [ 412 , "changed" , 2 , true ],
          many: [ 1 , [ "not-there" ] ],
          listed: true,
          codes: [ "not_found" , "not_listed" , "not_allowed" , "bad_request" , "bad_request" ],
          describes: true,
     } );
     // The browser writes down each answer with an error status, and nothing else.
     expect( problems.filter( ( text ) => !/status of 4\d\d/.test( text ) ) ).toEqual( [] );
} );

test( "texts fill elements that come later" , async ( { owner } ) => {
     await owner.goto( "/test" );
     const frame = await frameOf( owner );
     await frame.evaluate( () => {
          const box = document.createElement( "div" );
          const inner = document.createElement( "button" );
          inner.id = "later";
          inner.dataset.i18n = "board.add";
          box.append( inner );
          document.body.append( box );
     } );
     await expect( frame.locator( "#later" ) ).toHaveText( "Add a card" );
     await frame.evaluate( () => { document.getElementById( "later" ).dataset.i18n = "title"; } );
     await expect( frame.locator( "#later" ) ).toHaveText( "Start" );
} );

test( "views: back, forward, reload and a copied address" , async ( { owner , context } ) => {
     await owner.goto( "/test" );
     let frame = await frameOf( owner );
     await expect( viewIn( owner ) ).toHaveText( "/" );
     const go = ( view , options ) => frame.evaluate( ( [ view , options ] ) => host.go( view , options ).then( () => host.view ) , [ view , options ] );
     expect( await go( "/card/k7" ) ).toBe( "/card/k7" );
     await expect( owner ).toHaveURL( "/test/card/k7" );
     await go( "/card/k8" , { replace: true } );
     await go( "/card/k9/" );
     await expect( owner ).toHaveURL( "/test/card/k9" );

     await frame.evaluate( () => { window.sameFrame = true; } );
     await owner.goBack();
     await expect( viewIn( owner ) ).toHaveText( "/card/k8" );
     await owner.goBack();
     await expect( viewIn( owner ) ).toHaveText( "/" );
     await owner.goForward();
     await expect( viewIn( owner ) ).toHaveText( "/card/k8" );
     expect( await frame.evaluate( () => [ window.sameFrame , host.view ] ) ).toEqual( [ true , "/card/k8" ] );

     await owner.reload();
     frame = await frameOf( owner );
     await expect( viewIn( owner ) ).toHaveText( "/card/k8" );
     const copy = await context.newPage();
     await copy.goto( owner.url() );
     await frameOf( copy );
     await expect( viewIn( copy ) ).toHaveText( "/card/k8" );
} );

test( "a view cannot leave its page" , async ( { owner } ) => {
     await owner.goto( "/test/card/k7" );
     const frame = await frameOf( owner );
     const refused = await frame.evaluate( async () => {
          const views = [
               "card" , "" , "//other.example" , "/a//b" , "/a?b" , "/a#b" , "/a%20b" , "/a b" , "/é" , "/../hostile" , "/a/.." , "/./a" , "/\\other.example",
               "/a\n" , "/reports" , "/reports/k7" , "/~home" , "/" + "a".repeat( 2000 ) , 7 , null,
          ];
          const codes = await Promise.all( views.map( ( view ) => host.go( view ).then( () => view , ( error ) => error.code ) ) );
          return codes.filter( ( code ) => code !== "bad_input" );
     } );
     expect( refused ).toEqual( [] );
     await expect( owner ).toHaveURL( "/test/card/k7" );
     expect( await frame.evaluate( () => host.go( "/reportsk7" ).then( () => host.view ) ) ).toBe( "/reportsk7" );
} );

test( "an address is written in one way" , async ( { owner } ) => {
     await owner.goto( "/test/~home/card/k7/" );
     await frameOf( owner );
     await expect( owner ).toHaveURL( "/test/card/k7" );
     await expect( viewIn( owner ) ).toHaveText( "/card/k7" );
} );

test( "every address that leads nowhere looks the same" , async ( { owner , browser , host } ) => {
     for ( const path of [ "/none" , "/Test" , "/test/%61" , "/test/~none" , "/_host/none-such" ] ) {
          const answer = await owner.goto( path );
          if ( path.startsWith( "/_host/" ) ) { expect( answer.status() ).toBe( 404 ); continue; }
          await expect( owner.getByRole( "heading" , { name: "Nothing here" } ) ).toBeVisible();
          await expect( owner.locator( "iframe" ) ).toHaveCount( 0 );
     }
     // Someone signed out cannot tell which of them is an app.
     const stranger = await ( await browser.newContext( { baseURL: host.address } ) ).newPage();
     for ( const path of [ "/test" , "/none" ] ) {
          await stranger.goto( path );
          await expect( stranger.getByRole( "heading" , { name: "Sign in" , exact: true } ) ).toBeVisible();
          await expect( stranger.locator( "#bar" ) ).toBeHidden();
     }
     await stranger.context().close();
} );

test( "a key is replaced before it ends" , async ( { owner } ) => {
     await owner.clock.install();
     const calls = callsOf( owner );
     await owner.goto( "/test" );
     const frame = await frameOf( owner );
     const list = () => frame.evaluate( () => host.docs.list( "cards" ).then( () => "fine" , ( error ) => error.code ) );
     const opened = () => calls.filter( ( call ) => call.verb === "session.open_page" ).length;
     expect( [ await list() , opened() ] ).toEqual( [ "fine" , 1 ] );
     await owner.clock.fastForward( "08:30" );
     expect( await list() ).toBe( "fine" );
     await expect.poll( opened ).toBe( 2 );
     await expect.poll( async () => {
          await list();
          return new Set( calls.filter( ( call ) => call.verb === "docs.list" ).map( ( call ) => call.key ) ).size;
     } ).toBe( 2 );
     expect( opened() ).toBe( 2 );
} );

test( "a restart of the host goes unnoticed" , async ( { owner , host } ) => {
     await owner.goto( "/test" );
     const frame = await frameOf( owner );
     await host.halt();
     const offline = await frame.evaluate( () => host.docs.list( "cards" ).catch( ( error ) => [ error.code , error.status ] ) );
     expect( offline ).toEqual( [ "offline" , 0 ] );
     await host.launch();
     const calls = callsOf( owner );
     const saved = await frame.evaluate( () => Promise.all( [ 1 , 2 , 3 , 4 , 5 ].map( ( n ) => host.docs.create( "cards" , { n } ) ) ).then( ( all ) => all.length ) );
     expect( saved ).toBe( 5 );
     expect( calls.filter( ( call ) => call.verb === "session.open_page" ) ).toHaveLength( 1 );
} );

test( "a session that ends closes the page" , async ( { owner , context } ) => {
     await owner.goto( "/test" );
     const frame = await frameOf( owner );
     const account = await context.newPage();
     await account.goto( "/_host/account" );
     await account.getByRole( "button" , { name: "Sign out" } ).click();
     await expect( account.getByRole( "heading" , { name: "Sign in" , exact: true } ) ).toBeVisible();
     await frame.evaluate( () => { host.docs.list( "cards" ).catch( () => {} ); } );
     await expect( owner.getByRole( "heading" , { name: "Sign in" , exact: true } ) ).toBeVisible();
     await expect( owner.locator( "iframe" ) ).toHaveCount( 0 );
     await expect( owner ).toHaveURL( "/test" );
} );

test( "at most 100 requests of a page wait at once" , async ( { owner } ) => {
     await owner.goto( "/test" );
     const frame = await frameOf( owner );
     let held = 0;
     let release;
     const released = new Promise( ( resolve ) => { release = resolve; } );
     await owner.route( "**/_host/api" , async ( route ) => { held++; await released; await route.continue(); } );
     const codes = frame.evaluate( () => {
          const all = Array.from( { length: 105 } , () => host.send( "people.me" ).then( () => "fine" , ( error ) => error.code ) );
          return Promise.all( all );
     } );
     await expect.poll( () => held ).toBe( 100 );
     release();
     const counted = Object.groupBy( await codes , ( code ) => code );
     expect( [ counted.fine.length , counted.too_many_requests.length ] ).toEqual( [ 100 , 5 ] );
} );

test( "on a phone the page has the whole window below the bar" , async ( { owner } ) => {
     await owner.setViewportSize( { width: 375 , height: 667 } );
     await owner.goto( "/test" );
     await frameOf( owner );
     const [ bar , frame ] = [ await owner.locator( "#bar" ).boundingBox() , await owner.locator( "iframe" ).boundingBox() ];
     expect( frame ).toEqual( { x: 0 , y: bar.height , width: 375 , height: 667 - bar.height } );
     expect( await owner.evaluate( () => document.documentElement.scrollHeight ) ).toBe( 667 );
} );
