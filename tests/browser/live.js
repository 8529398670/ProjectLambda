// The tests of what a page hears by itself, for docs of both modes.
import { expect , frameOf , test , another } from "./fixtures.js";
import { answering , make , openApp , read , run , settle , share , together } from "./share.js";
import { comeBack , goAway } from "./waiting.js";

const usual = ( isReadable ) => `new_docs: {encryption: ${isReadable ? "host-readable" : "end-to-end"}}`;
const set = ( frame , id , title ) => run( frame , ( id , title ) => host.docs.set( "cards" , id , { title } ).then( () => "" ) , id , title );
const line = ( page ) => page.locator( "#news" );
// Everything that the page heard, in a list of its window.
const watch = ( frame , what ) => frame.evaluate( ( what ) => {
	window.seen = [];
	window.stopWatching = host.docs.watch( "cards" , what , ( found ) => window.seen.push( found && ( found.items ? found.items.map( ( { data } ) => data.title ).sort() : found.data.title ) ) );
} , what );
const seen = ( frame ) => frame.evaluate( () => window.seen.at( -1 ) );
const listens = ( frame , where ) => frame.evaluate( ( where ) => {
	window.heard = [];
	window.ended = false;
	window.line = host.channel( where , { ended: () => { window.ended = true; } } );
	window.line.on( "point" , ( data , { by } ) => window.heard.push( [ data , by ?? null ] ) );
} , where );
const heard = ( frame ) => frame.evaluate( () => window.heard );
const isStreaming = ( page ) => expect.poll( () => page.evaluate( () => Live.id !== null ) ).toBe( true );

export function liveTests( isReadable ) {
	test( "what was read without a connection is read again" , async ( { owner , browser , host } ) => {
		await together( { owner , browser , host , isReadable } , "Abe" , async ( { page , mine , theirs , other } ) => {
			await make( mine , "away" );
			await answering( owner , "yes" , () => share( mine , "away" , [ { account: other , can: "change" } ] ) );
			await watch( theirs , "away" );
			await expect.poll( () => seen( theirs ) ).toBe( "away" );
			await isStreaming( page );
			await goAway( page );
			expect( await set( mine , "away" , "newer" ) ).toBe( "" );
			// The word of a change still comes through here, while nothing can be read any more.
			await page.waitForTimeout( 1500 );
			expect( await seen( theirs ) ).toBe( "away" );
			await comeBack( page );
			await expect.poll( () => seen( theirs ) ).toBe( "newer" );
		});
	});

	test( "a change shows on the other screen by itself" , async ( { owner , browser , host } ) => {
		await together( { owner , browser , host , isReadable } , "Ada" , async ( { page , mine , theirs , other } ) => {
			await make( mine , "live" );
			await answering( owner , "yes" , () => share( mine , "live" , [ { account: other , can: "change" } ] ) );
			await watch( theirs , "live" );
			await expect.poll( () => seen( theirs ) ).toBe( "live" );
			await isStreaming( page );
			// Also through a line on which every request takes a while.
			host.tunnel.delay = 100;
			const start = Date.now();
			await set( mine , "live" , "Now" );
			await expect.poll( () => seen( theirs ) , { intervals: [ 20 ] } ).toBe( "Now" );
			console.log( `took ${Date.now() - start} ms` );
			host.tunnel.delay = 0;
			expect( Date.now() - start ).toBeLessThan( 3000 );

			// A query gives what fits it, and nothing twice.
			await theirs.evaluate( () => window.stopWatching() );
			await watch( theirs , {} );
			await expect.poll( () => seen( theirs ) ).toEqual( [ "Now" ] );
			await make( mine , "hidden" );
			await set( mine , "live" , "Again" );
			await expect.poll( () => seen( theirs ) ).toEqual( [ "Again" ] );
			await set( mine , "live" , "Again" );
			expect( await theirs.evaluate( () => window.seen.length ) ).toBe( 2 );

			// The right ends, and so does what they see.
			await run( mine , ( account ) => host.docs.unshare( "cards" , "live" , { account } ).then( () => "" ) , other );
			await expect.poll( () => seen( theirs ) ).toEqual( [] );
			await set( mine , "live" , "Not for them" );
			await owner.waitForTimeout( 300 );
			expect( await seen( theirs ) ).toEqual( [] );
		});
	});

	test( "a page hears what its person may do now, and the button who has a doc" , async ( { owner , browser , host } ) => {
		await together( { owner , browser , host , isReadable } , "Lou" , async ( { page , mine , theirs , other } ) => {
			await make( mine , "rights" );
			await mine.evaluate( async () => {
				const script = document.createElement( "script" );
				script.src = "/_host/lib/pieces.js";
				document.head.append( script );
				await customElements.whenDefined( "host-share" );
				const button = document.createElement( "host-share" );
				button.setAttribute( "collection" , "cards" );
				button.setAttribute( "doc" , "rights" );
				document.body.append( button );
			});
			const faces = mine.locator( "host-share .host-face" );
			await expect( mine.locator( "host-share button" ) ).toBeVisible();
			await expect( faces ).toHaveCount( 0 );
			await isStreaming( owner );
			const give = ( can ) => share( mine , "rights" , [ { account: other , can } ] );
			await answering( owner , "yes" , () => give( "read" ) );
			await expect( faces ).toHaveCount( 1 );
			// What a page shares itself is no news to it.
			await expect( line( owner ) ).toBeHidden();
			await theirs.evaluate( () => {
				window.can = [];
				window.told = 0;
				host.docs.watch( "cards" , "rights" , ( doc ) => window.can.push( doc?.can ?? null ) );
				host.onChange( () => { window.told++; } );
			});
			const can = () => theirs.evaluate( () => window.can.at( -1 ) );
			await expect.poll( can ).toBe( "read" );
			await isStreaming( page );
			await give( "change" );
			await expect.poll( can ).toBe( "change" );
			await expect.poll( () => theirs.evaluate( () => window.told ) ).toBeGreaterThan( 0 );
			// Also when it changed while the page heard nothing.
			await page.evaluate( () => Live.close() );
			await give( "read" );
			await page.evaluate( () => { Live.open(); } );
			await expect.poll( can ).toBe( "read" );
			await run( mine , ( account ) => host.docs.unshare( "cards" , "rights" , { account } ).then( () => "" ) , other );
			await expect.poll( can ).toBe( null );
			await expect( faces ).toHaveCount( 0 );
		});
	});

	test( "a page hears of others, or a line says so" , async ( { owner , host } ) => {
		await settle( owner , "cards" , usual( isReadable ) );
		const mine = await openApp( owner , host );
		await make( mine , "shown" );
		const second = await owner.context().newPage();
		const other = await openApp( second , host );
		expect( await read( other , "shown" ) ).toBe( "shown" );
		await isStreaming( second );
		// What a page does itself is no news.
		await set( other , "shown" , "Own" );
		await second.waitForTimeout( 300 );
		await expect( line( second ) ).toBeHidden();
		await set( mine , "shown" , "Theirs" );
		await expect( line( second ) ).toBeVisible();
		await second.locator( "#news-again" ).click();
		await expect( line( second ) ).toBeHidden();

		const again = await frameOf( second );
		await expect.poll( () => again.evaluate( () => typeof host ) ).toBe( "object" );
		await again.evaluate( () => { window.changes = []; host.onChange( ( docs ) => window.changes.push( ...docs ) ); } );
		await second.waitForTimeout( 200 );
		await set( mine , "shown" , "Third" );
		await expect.poll( () => again.evaluate( () => window.changes.map( ( { collection , id , deleted } ) => [ collection , id , deleted ] ) ) ).toEqual( [ [ "cards" , "shown" , false ] ] );
		await run( mine , () => host.files.put( "cards" , "shown" , new File( [ "a" ] , "a.txt" , { type: "text/plain" } ) ).then( () => "" ) );
		await expect.poll( () => again.evaluate( () => window.changes.length ) ).toBeGreaterThan( 1 );
		await expect( line( second ) ).toBeHidden();
		await second.close();
	});

	test( "nothing is lost when the line breaks again and again" , async ( { owner , browser , host } ) => {
		test.slow();
		await together( { owner , browser , host , isReadable } , "Eve" , async ( { page , mine , theirs , other } ) => {
			const ids = [ "one" , "two" , "three" ];
			for ( const id of ids ) {
				await make( mine , id );
				const give = () => share( mine , id , [ { account: other , can: "change" } ] );
				// The person is asked the first time only.
				await ( id === "one" ? answering( owner , "yes" , give ) : give() );
			}
			const second = await owner.context().newPage();
			const third = await openApp( second , host );
			const all = [ [ owner , mine ] , [ page , theirs ] , [ second , third ] ];
			const shown = ( frame ) => frame.evaluate( () => window.titles );
			for ( const [ page , frame ] of all ) {
				await frame.evaluate( () => { host.docs.watch( "cards" , {} , ( { items } ) => { window.titles = Object.fromEntries( items.map( ( { id , data } ) => [ id , data.title ] ) ); } ); } );
				await isStreaming( page );
			}
			for ( let at = 0; at < 200; at++ ) {
				const [ page ] = all[ at % 3 ];
				await page.evaluate( ( wait ) => {
					Live.close();
					setTimeout( () => Live.open() , wait );
				} , at % 7 * 10 );
				const [ , saver ] = all[ ( at + 1 ) % 3 ];
				expect( await set( saver , ids[ at % 2 ] , `${at}` ) ).toBe( "" );
			}
			for ( const [ , frame ] of all ) await expect.poll( () => shown( frame ) , { timeout: 15_000 } ).toMatchObject( { one: "198" , two: "199" , three: "three" } );
			await second.close();
		});
	});

	test( "whoever comes last sees who was there before" , async ( { owner , browser , host } ) => {
		await together( { owner , browser , host , isReadable } , "Lou" , async ( { mine , theirs , other } ) => {
			await make( mine , "late" );
			await answering( owner , "yes" , () => share( mine , "late" , [ { account: other , can: "change" } ] ) );
			const look = ( frame ) => frame.evaluate( () => { host.here( { collection: "cards" , id: "late" } , ( people ) => { window.late = people.map( ( { name } ) => name ).sort(); } ); } );
			for ( const [ frame , names ] of [ [ mine , [ "Sam" ] ] , [ theirs , [ "Lou" , "Sam" ] ] ] ) {
				await look( frame );
				await expect.poll( () => frame.evaluate( () => window.late ) ).toEqual( names );
			}
			await expect.poll( () => mine.evaluate( () => window.late ) ).toEqual( [ "Lou" , "Sam" ] );
		});
	});

	test( "messages, and who is here" , async ( { owner , browser , host } ) => {
		await together( { owner , browser , host , isReadable } , "Bea" , async ( { page , mine , theirs , sam , other } ) => {
			const where = { collection: "cards" , id: "table" };
			await make( mine , "table" );
			await answering( owner , "yes" , () => share( mine , "table" , [ { account: other , can: "change" } ] ) );
			await listens( mine , where );
			await listens( theirs , where );
			await mine.evaluate( ( where ) => { host.here( where , ( people ) => { window.people = people.map( ( { name } ) => name ).sort(); } ); } , where );
			await expect.poll( () => mine.evaluate( () => window.people ) ).toEqual( [ "Sam" ] );
			await theirs.evaluate( ( where ) => { window.away = host.here( where , () => {} ); } , where );
			await expect.poll( () => mine.evaluate( () => window.people ) ).toEqual( [ "Bea" , "Sam" ] );

			await mine.evaluate( () => window.line.send( "point" , { x: 1 } ) );
			await expect.poll( () => heard( theirs ) ).toEqual( [ [ { x: 1 } , sam ] ] );
			await theirs.evaluate( () => window.line.send( "point" , { x: 2 } ) );
			await expect.poll( () => heard( mine ) ).toEqual( [ [ { x: 2 } , other ] ] );
			// Of many at once the last one is there, and not all of them.
			await mine.evaluate( () => { for ( let x = 0; x < 200; x++ ) window.line.send( "point" , { x } ); } );
			await expect.poll( async () => ( await heard( theirs ) ).at( -1 )[ 0 ] ).toEqual( { x: 199 } );
			expect( ( await heard( theirs ) ).length ).toBeLessThan( 20 );
			expect( await run( mine , () => window.line.send( "point" , "a".repeat( 17_000 ) ) ) ).toBe( "too_big" );

			// What comes a second time, or was changed on the way, is not given to the page.
			const count = ( await heard( theirs ) ).length;
			const outcome = await page.evaluate( async () => {
				const place = [ ...Live.places.values() ][ 0 ];
				const [ from , last ] = [ ...place.seen ].at( -1 );
				const said = [];
				const { tell } = Live;
				Live.tell = ( _ , event ) => said.push( event );
				const message = "AAAA";
				await Live.message( Live.page , { place: place.id , by: Page.current.me.id , from , number: last , message } );
				await Live.message( Live.page , { place: place.id , by: Page.current.me.id , from , number: last + 1 , message } );
				Live.tell = tell;
				return said;
			});
			expect( outcome ).toEqual( [] );
			expect( ( await heard( theirs ) ).length ).toBe( count );

			// Whoever can only read it listens, and says nothing.
			await share( mine , "table" , [ { account: other , can: "read" } ] );
			expect( await run( theirs , () => window.line.send( "point" , "no" ) ) ).toBe( "read_only" );
			// The ready-made piece shows the others only.
			await mine.evaluate( () => Promise.all( [ [ "link" , { rel: "stylesheet" , href: "/_host/lib/pieces.css" } ] , [ "script" , { src: "/_host/lib/pieces.js" } ] ].map( ( [ tag , values ] ) => new Promise( ( resolve ) => {
				const element = Object.assign( document.createElement( tag ) , values );
				element.addEventListener( "load" , resolve );
				document.head.append( element );
			}))));
			await mine.evaluate( () => {
				const here = document.createElement( "host-here" );
				here.setAttribute( "collection" , "cards" );
				here.setAttribute( "doc" , "table" );
				document.body.append( here );
			});
			await expect( mine.locator( "host-here .host-face" ) ).toHaveText( [ "B" ] );
			await theirs.evaluate( () => window.away() );
			await run( mine , ( account ) => host.docs.unshare( "cards" , "table" , { account } ).then( () => "" ) , other );
			await expect.poll( () => theirs.evaluate( () => window.ended ) ).toBe( true );
			await mine.evaluate( () => window.line.send( "point" , "secret" ) );
			await owner.waitForTimeout( 300 );
			expect( ( await heard( theirs ) ).length ).toBe( count );
		});
	});

	test( "a group has a channel, and a link listens" , async ( { owner , browser , host } ) => {
		await together( { owner , browser , host , isReadable } , "Cleo" , async ( { mine , theirs , sam , other } ) => {
			const { id: group } = await answering( owner , "yes" , () => run( mine , ( account ) => host.groups.create( "Game" , [ { account , can: "change" } ] ) , other ) );
			await listens( mine , { group } );
			await listens( theirs , { group } );
			await theirs.evaluate( () => window.line.send( "point" , "hi" ) );
			await expect.poll( () => heard( mine ) ).toEqual( [ [ "hi" , other ] ] );

			await make( mine , "seen" , { group } );
			const { address } = await answering( owner , "yes" , () => run( mine , () => host.links.make( { collection: "cards" , id: "seen" } ) ) );
			await another( browser , async ( page ) => {
				await page.goto( address );
				const frame = await frameOf( page );
				const where = { collection: "cards" , id: "seen" };
				await watch( frame , "seen" );
				await listens( frame , where );
				await expect.poll( () => seen( frame ) ).toBe( "seen" );
				await listens( mine , where );
				await isStreaming( page );
				await page.waitForTimeout( 300 );
				await mine.evaluate( () => window.line.send( "point" , "look" ) );
				await expect.poll( () => heard( frame ) ).toEqual( [ [ "look" , null ] ] );
				await set( mine , "seen" , "Changed" );
				await expect.poll( () => seen( frame ) ).toBe( "Changed" );
				// It says nothing, and is not among those who are here.
				expect( await run( frame , () => window.line.send( "point" , "no" ) ) ).toBe( "read_only" );
				expect( await run( frame , ( where ) => host.send( "channels.open" , { ...where , here: true } ) , where ) ).toBe( "not_allowed" );
				expect( await page.evaluate( ( id ) => document.documentElement.innerHTML.includes( id ) , sam ) ).toBe( false );
			});
		});
	});
}
