// Changes that wait for the host, when everything goes wrong: lost answers, closed tabs, no room,
// rights that ended, and people who change the same at random. For docs of both modes.
import { another , expect , invite , isOpen , join , signIn , test } from "./fixtures.js";
import { randomly } from "./random.js";
import { allow , answering , make , openApp , read , run , settle , share , together } from "./share.js";
import { comeBack , goAway , isSent } from "./waiting.js";

const usual = ( isReadable , more = "" ) => `new_docs: {encryption: ${isReadable ? "host-readable" : "end-to-end"}}\n${more}`;
const set = ( frame , id , title ) => run( frame , ( id , title ) => host.docs.set( "cards" , id , { title } ).then( () => "" ) , id , title );
const states = ( page ) => page.evaluate( () => [ ...Waiting.entries.values() ].map( ( { state } ) => state ) );
const add = ( frame , id ) => run( frame , ( id ) => host.docs.addToNumber( "cards" , id , "n" , 1 ).then( ( { value } ) => value ) , id );
const number = ( frame , id ) => run( frame , ( id ) => host.docs.get( "cards" , id ).then( ( { data } ) => data.n ) , id );

export function hardTests( isReadable ) {
	test( "an answer that got lost counts once" , async ( { owner , host } ) => {
		test.slow();
		await settle( owner , "cards" , usual( isReadable ) );
		const frame = await openApp( owner , host );
		// losing loses the answer to one request. Whether the host got that request, varies.
		const losing = ( which , isHeard ) => {
			let count = 0;
			host.tunnel.meddle = async ( { path } , forward ) => {
				if ( path !== "/_host/sealed" || count++ !== which ) return forward();
				if ( isHeard ) await forward();
				return null;
			};
		};
		for ( let which = 0; which < 5; which++ ) {
			for ( const isHeard of [ true , false ] ) {
				const id = `lost-${which}-${isHeard}`;
				await make( frame , id );
				losing( which , isHeard );
				expect( await add( frame , id ) , id ).toBe( 1 );
				await isSent( owner );
				host.tunnel.meddle = null;
				expect( await number( frame , id ) , `${id}, online` ).toBe( 1 );

				await goAway( owner );
				await add( frame , id );
				await add( frame , id );
				await owner.evaluate( () => { Waiting.SPREAD = 0; } );
				losing( which , isHeard );
				await comeBack( owner );
				await isSent( owner );
				host.tunnel.meddle = null;
				expect( await number( frame , id ) , `${id}, after waiting` ).toBe( 3 );
				expect( await states( owner ) ).toEqual( [] );
			}
		}
	});

	test( "tabs that close leave nothing behind" , async ( { owner , host } ) => {
		await settle( owner , "cards" , usual( isReadable ) );
		const frame = await openApp( owner , host );
		await make( frame , "tabs" );
		const second = await owner.context().newPage();
		const other = await openApp( second , host );
		await read( other , "tabs" );
		for ( const one of [ frame , other ] ) await one.evaluate( () => { host.docs.watch( "cards" , "tabs" , ( { data } ) => { window.shown = data.n; } ); } );
		await goAway( owner );
		await expect.poll( () => second.evaluate( () => Away.check() ) ).toBe( true );
		await add( frame , "tabs" );
		await add( other , "tabs" );
		// Each tab knows what the other one changed.
		await expect.poll( () => number( frame , "tabs" ) ).toBe( 2 );
		for ( const one of [ frame , other ] ) await expect.poll( () => one.evaluate( () => window.shown ) ).toBe( 2 );
		await second.close();
		await comeBack( owner );
		await isSent( owner );
		expect( await number( frame , "tabs" ) ).toBe( 2 );

		// The last tab closes, and the next one that opens sends it.
		await goAway( owner );
		await add( frame , "tabs" );
		const third = await owner.context().newPage();
		await owner.close();
		await third.context().setOffline( false );
		const last = await openApp( third , host );
		await expect.poll( () => number( last , "tabs" ) , { timeout: 15_000 } ).toBe( 3 );
	});

	test( "what does not fit is not saved, and says so" , async ( { owner , host } ) => {
		await settle( owner , "cards" , usual( isReadable ) );
		const frame = await openApp( owner , host );
		await make( frame , "full" );
		await goAway( owner );
		await owner.evaluate( () => { Page.current.offline.max_size = 1; } );
		expect( await set( frame , "full" , "First" ) ).toBe( "" );
		expect( await set( frame , "full" , "Second" ) ).toBe( "storage_full" );
		expect( await read( frame , "full" ) ).toBe( "First" );
		await comeBack( owner );
		await isSent( owner );
		expect( await read( frame , "full" ) ).toBe( "First" );
	});

	test( "typing whose answer got lost asks nothing" , async ( { owner , host } ) => {
		await settle( owner , "cards" , usual( isReadable ) );
		const frame = await openApp( owner , host );
		await make( frame , "typed" );
		await goAway( owner );
		for ( const title of [ "A" , "AB" , "ABC" ] ) await set( frame , "typed" , title );
		await owner.evaluate( () => { Waiting.SPREAD = 0; } );
		// Every request arrives, and for a while no answer does. The wait doubles with each one.
		let lost = 0;
		host.tunnel.meddle = async ( { path } , forward ) => {
			if ( path !== "/_host/sealed" || lost > 2 ) return forward();
			const isSaved = ( await owner.evaluate( () => [ ...Waiting.entries.values() ].some( ( { wasSent } ) => wasSent ) ) );
			const answer = await forward();
			if ( !isSaved ) return answer;
			lost++;
			return null;
		};
		await comeBack( owner );
		await isSent( owner );
		host.tunnel.meddle = null;
		expect( lost ).toBeGreaterThan( 0 );
		expect( await states( owner ) ).toEqual( [] );
		expect( await read( frame , "typed" ) ).toBe( "ABC" );
	});

	test( "one that is left out takes nothing with it" , async ( { owner , host } ) => {
		await settle( owner , "cards" , usual( isReadable ) );
		const frame = await openApp( owner , host );
		await make( frame , "steps" );
		await goAway( owner );
		for ( const title of [ "One" , "Two" , "Three" ] ) await set( frame , "steps" , title );
		await owner.evaluate( () => Waiting.drop( Waiting.sorted( Waiting.entries.values() )[ 0 ].once ) );
		await comeBack( owner );
		await isSent( owner );
		expect( await states( owner ) ).toEqual( [] );
		expect( await read( frame , "steps" ) ).toBe( "Three" );

		// It is left out just before it goes, and one that is on its way cannot be.
		await goAway( owner );
		await add( frame , "steps" );
		await owner.evaluate( () => {
			Waiting.SPREAD = 0;
			const { settle , ask } = Waiting;
			Waiting.settle = async ( ...given ) => {
				Waiting.settle = settle;
				const found = await settle.apply( Waiting , given );
				window.isOut = await Waiting.undo( [ ...Waiting.entries.values() ] );
				return found;
			};
			Waiting.ask = async ( page , batches ) => {
				if ( batches.some( ( { changes } ) => changes.length > 0 ) ) window.isLate = await Waiting.undo( batches.map( ( { entry } ) => entry ) );
				return ask.call( Waiting , page , batches );
			};
		});
		await comeBack( owner );
		await expect.poll( () => owner.evaluate( () => window.isOut ) , { timeout: 15_000 } ).toBe( true );
		await isSent( owner );
		expect( await number( frame , "steps" ) ).toBe( null );
		await goAway( owner );
		await add( frame , "steps" );
		await comeBack( owner );
		await isSent( owner );
		expect( await owner.evaluate( () => window.isLate ) ).toBe( false );
		expect( await number( frame , "steps" ) ).toBe( 1 );
	});

	test( "trying again never counts twice" , async ( { owner , host } ) => {
		await settle( owner , "cards" , usual( isReadable ) );
		const frame = await openApp( owner , host );
		for ( const id of [ "again-a" , "again-b" ] ) await make( frame , id );
		await goAway( owner );
		for ( const id of [ "again-a" , "again-b" ] ) await add( frame , id );
		// The host saves them, and then says that something went wrong.
		await owner.evaluate( () => {
			Waiting.SPREAD = 0;
			const { ask } = Waiting;
			Waiting.ask = async ( page , batches ) => {
				const answers = await ask.call( Waiting , page , batches );
				if ( !batches.some( ( { changes } ) => changes.length > 0 ) ) return answers;
				Waiting.ask = async () => { throw new HostError( 500 , { code: "host_failed" , message: "No." , source: "host" } ); };
				setTimeout( () => { Waiting.ask = ask; } , 1500 );
				throw new HostError( 500 , { code: "host_failed" , message: "No." , source: "host" } );
			};
		});
		await comeBack( owner );
		await isSent( owner );
		await owner.waitForTimeout( 2000 );
		await owner.evaluate( async () => { for ( const once of [ ...Waiting.entries.keys() ] ) await Waiting.again( once ); } );
		await isSent( owner );
		expect( await states( owner ) ).toEqual( [] );
		for ( const id of [ "again-a" , "again-b" ] ) expect( await number( frame , id ) ).toBe( 1 );
	});

	test( "tabs are quiet while the host is away" , async ( { owner , host } ) => {
		await settle( owner , "cards" , usual( isReadable ) );
		const frame = await openApp( owner , host );
		await make( frame , "quiet" );
		const second = await owner.context().newPage();
		await openApp( second , host );
		await goAway( owner );
		await expect.poll( () => second.evaluate( () => Away.check() ) ).toBe( true );
		for ( const page of [ owner , second ] ) await page.evaluate( () => {
			const { load } = Waiting;
			window.loads = 0;
			Waiting.load = () => { window.loads++; return load.call( Waiting ); };
		});
		await add( frame , "quiet" );
		await owner.waitForTimeout( 1500 );
		for ( const page of [ owner , second ] ) expect( await page.evaluate( () => window.loads ) ).toBeLessThan( 4 );
		await second.close();
		await comeBack( owner );
		await isSent( owner );
	});

	test( "a file does not wait behind something that was refused" , async ( { owner , host } ) => {
		await settle( owner , "cards" , usual( isReadable ) );
		const frame = await openApp( owner , host );
		for ( const id of [ "held" , "seen" ] ) await make( frame , id );
		await goAway( owner );
		await add( frame , "held" );
		await owner.evaluate( () => Waiting.stop( [ ...Waiting.entries.values() ][ 0 ] , "refused" , { code: "read_only" } ) );
		await add( frame , "held" );
		await comeBack( owner );
		await owner.waitForTimeout( 500 );
		expect( await run( frame , () => host.files.put( "cards" , "held" , new File( [ "a" ] , "a.txt" , { type: "text/plain" } ) ) ) ).toBe( "cannot_wait" );
		// The others are read from the host as always.
		const found = await run( frame , () => host.docs.query( "cards" , {} ) );
		expect( found.offline ).toBe( undefined );
		await owner.evaluate( () => Waiting.again( Waiting.sorted( Waiting.entries.values() )[ 0 ].once ) );
		await isSent( owner );
		expect( await number( frame , "held" ) ).toBe( 2 );
	});

	test( "a doc that is gone for good comes back with the change" , async ( { owner , browser , host } ) => {
		await together( { owner , browser , host , isReadable } , "Eli" , async ( { mine , theirs , other } ) => {
			await make( mine , "purged" );
			await answering( owner , "yes" , () => share( mine , "purged" , [ { account: other , can: "change" } ] ) );
			await read( mine , "purged" );
			await goAway( owner );
			await add( mine , "purged" );
			await set( mine , "purged" , "Mine" );
			await owner.evaluate( () => { Waiting.SPREAD = 0; } );
			expect( await run( theirs , () => host.docs.delete( "cards" , "purged" ).then( () => "" ) ) ).toBe( "" );
			await comeBack( owner );
			await expect.poll( () => states( owner ) , { timeout: 15_000 } ).toEqual( [ "asks" , "asks" ] );
			expect( await run( mine , () => host.docs.purge( "cards" , "purged" ).then( () => "" ) ) ).toBe( "" );
			await owner.locator( "#waiting-line" ).click();
			await owner.locator( "#waiting-list" ).getByRole( "button" , { name: "Bring it back" } ).first().click();
			await expect.poll( () => states( owner ) , { timeout: 15_000 } ).toEqual( [] );
			expect( [ await read( mine , "purged" ) , await number( mine , "purged" ) ] ).toEqual( [ "Mine" , 1 ] );
		});
	});

	test( "many large ones arrive, also with a wrong clock" , async ( { owner , host } ) => {
		test.slow();
		await settle( owner , "cards" , usual( isReadable ) );
		const frame = await openApp( owner , host );
		await make( frame , "clock" );
		// Without a limit of its own it hears from the host that it is too much.
		if ( isReadable ) await owner.evaluate( () => { Waiting.MOST_SIZE = Infinity; } );
		// The clock of this browser is half a year late.
		await owner.evaluate( () => {
			const Right = Date;
			const late = 180 * 24 * 60 * 60 * 1000;
			window.Date = class extends Right {
				constructor( ...given ) { super( ...given.length === 0 ? [ Right.now() - late ] : given ); }
				static now() { return Right.now() - late; }
			};
		});
		await goAway( owner );
		await add( frame , "clock" );
		expect( await run( frame , async () => {
			for ( let at = 0; at < 50; at++ ) await host.docs.create( "cards" , { title: `Large ${at}` , text: "x".repeat( 400_000 ) } , { id: `large-${at}` } );
			return "";
		})).toBe( "" );
		await comeBack( owner );
		await isSent( owner );
		expect( await states( owner ) ).toEqual( [] );
		expect( await number( frame , "clock" ) ).toBe( 1 );
		for ( const at of [ 0 , 25 , 49 ] ) expect( await read( frame , `large-${at}` ) ).toBe( `Large ${at}` );
	});

	test( "a group that nobody could be asked about" , async ( { owner , host } ) => {
		// asking loses the connection while the person is asked.
		const asking = () => owner.evaluate( () => {
			const { mayPlace } = Sharing;
			const { check } = Away;
			window.asked = 0;
			Sharing.mayPlace = async ( ...given ) => {
				if ( ++window.asked > 1 ) { Sharing.mayPlace = mayPlace; return mayPlace.apply( Sharing , given ); }
				Away.check = async () => { Away.check = check; return true; };
				throw Waiting.offline();
			};
		});
		await settle( owner , "cards" , usual( isReadable , "offline: read" ) );
		let frame = await openApp( owner , host );
		await asking();
		expect( await make( frame , "refused" ) ).toMatch( /^(offline|unreachable)$/ );
		expect( await states( owner ) ).toEqual( [] );
		expect( await read( frame , "refused" ) ).toBe( "not_found" );

		// It waits otherwise, and the question comes before it is sent.
		await settle( owner , "cards" , usual( isReadable ) );
		frame = await openApp( owner , host );
		await asking();
		expect( await make( frame , "placed" ) ).toBe( "" );
		await isSent( owner );
		expect( await owner.evaluate( () => window.asked ) ).toBeGreaterThan( 1 );
		expect( await states( owner ) ).toEqual( [] );
		expect( await read( frame , "placed" ) ).toBe( "placed" );
	});

	test( "somebody who saves in between is asked about" , async ( { owner , browser , host } ) => {
		await together( { owner , browser , host , isReadable } , "Ida" , async ( { mine , theirs , other } ) => {
			await make( mine , "between" );
			await answering( owner , "yes" , () => share( mine , "between" , [ { account: other , can: "change" } ] ) );
			await read( mine , "between" );
			await read( theirs , "between" );
			await goAway( owner );
			await add( mine , "between" );
			await set( mine , "between" , "Mine" );
			// They save after the doc was looked at, and before the changes arrive.
			let saved = null;
			await owner.exposeFunction( "saveTheirs" , async () => { saved ??= await set( theirs , "between" , "Theirs" ); } );
			await owner.evaluate( () => {
				Waiting.SPREAD = 0;
				const { ask } = Waiting;
				Waiting.ask = async ( page , batches ) => {
					if ( batches.some( ( { changes } ) => changes.length > 0 ) ) await window.saveTheirs();
					return ask.call( Waiting , page , batches );
				};
			});
			await comeBack( owner );
			await expect.poll( () => states( owner ) , { timeout: 15_000 } ).toEqual( [ "asks" ] );
			expect( saved ).toBe( "" );
			expect( [ await read( theirs , "between" ) , await number( theirs , "between" ) ] ).toEqual( [ "Theirs" , 1 ] );
		});
	});

	test( "a busy host after a lost answer counts once" , async ( { owner , host } ) => {
		await settle( owner , "cards" , usual( isReadable ) );
		const frame = await openApp( owner , host );
		await make( frame , "busy" );
		await owner.evaluate( () => {
			const { change } = Docs;
			const { ask } = Waiting;
			const busy = () => new HostError( 429 , { code: "too_many_requests" , message: "Later." , source: "host" } );
			let tries = 0;
			// The first one is saved, and then the host is too busy to say so.
			Docs.change = async ( ...given ) => {
				if ( tries++ > 0 ) throw busy();
				await change.apply( Docs , given );
				throw Waiting.offline();
			};
			Waiting.ask = async () => { throw busy(); };
			setTimeout( () => {
				Docs.change = change;
				Waiting.ask = ask;
			} , 2000 );
		});
		expect( await add( frame , "busy" ) ).toBe( 1 );
		await owner.waitForTimeout( 2000 );
		await isSent( owner );
		expect( await states( owner ) ).toEqual( [] );
		expect( await number( frame , "busy" ) ).toBe( 1 );
	});

	test( "many busy answers are one rest" , async ( { owner , host } ) => {
		await settle( owner , "cards" , usual( isReadable ) );
		const frame = await openApp( owner , host );
		await goAway( owner );
		for ( let at = 0; at < 20; at++ ) await make( frame , `rest-${at}` );
		await owner.evaluate( () => {
			Waiting.SPREAD = 0;
			const { ask , rest } = Waiting;
			window.rests = 0;
			Waiting.rest = ( time ) => { window.rests++; return rest.call( Waiting , time ); };
			Waiting.ask = async ( page , batches ) => {
				if ( batches.length === 0 ) return new Map();
				Waiting.ask = ask;
				const error = { code: "too_many_requests" , message: "Later." , source: "host" };
				return new Map( batches.map( ( { entry } ) => [ entry , { status: 429 , error } ] ) );
			};
		});
		await comeBack( owner );
		await isSent( owner );
		expect( await states( owner ) ).toEqual( [] );
		expect( await owner.evaluate( () => window.rests ) ).toBeLessThan( 4 );
		expect( await read( frame , "rest-19" ) ).toBe( "rest-19" );
	});

	test( "undo without the host goes back step by step, and never over somebody else" , async ( { owner , browser , host } ) => {
		await together( { owner , browser , host , isReadable } , "Una" , async ( { mine , theirs , other } ) => {
			const press = ( direction ) => owner.evaluate( ( direction ) => Undo.press( direction ) , direction );
			const lines = ( frame , id ) => run( frame , ( id ) => host.docs.get( "cards" , id ).then( ( { data } ) => data.lines ) , id );
			// Any other page is loaded anew.
			await mine.evaluate( () => { host.onChange( () => {} ); } );
			for ( const id of [ "list" , "by-steps" ] ) await make( mine , id );
			await answering( owner , "yes" , () => share( mine , "list" , [ { account: other , can: "change" } ] ) );
			for ( const title of [ "A" , "B" , "C" ] ) {
				// What follows sooner is the same step.
				await mine.waitForTimeout( 2100 );
				await set( mine , "by-steps" , title );
			}
			await read( mine , "by-steps" );
			await goAway( owner );
			for ( const title of [ "B" , "A" , "by-steps" ] ) {
				expect( await press( "undo" ) ).toBe( true );
				expect( await read( mine , "by-steps" ) ).toBe( title );
			}
			expect( await press( "redo" ) ).toBe( true );
			expect( await read( mine , "by-steps" ) ).toBe( "A" );
			await comeBack( owner );
			await isSent( owner );
			expect( await states( owner ) ).toEqual( [] );
			expect( await read( mine , "by-steps" ) ).toBe( "A" );

			// What they added after it stays, and what they wrote over it is theirs.
			await run( mine , () => host.docs.addToList( "cards" , "list" , "lines" , [ "mine" ] ).then( () => "" ) );
			await run( theirs , () => host.docs.addToList( "cards" , "list" , "lines" , [ "theirs" ] ).then( () => "" ) );
			await expect.poll( () => lines( mine , "list" ) ).toEqual( [ "mine" , "theirs" ] );
			await goAway( owner );
			expect( await press( "undo" ) ).toBe( true );
			expect( await lines( mine , "list" ) ).toEqual( [ "theirs" ] );
			await comeBack( owner );
			await isSent( owner );
			expect( await lines( theirs , "list" ) ).toEqual( [ "theirs" ] );
			await set( mine , "list" , "Mine" );
			await set( theirs , "list" , "Theirs" );
			await expect.poll( () => read( mine , "list" ) ).toBe( "Theirs" );
			await goAway( owner );
			expect( await press( "undo" ) ).toBe( false );
			expect( await read( mine , "list" ) ).toBe( "Theirs" );
			await comeBack( owner );
		});
	});

	test( "what others added stays in view" , async ( { owner , browser , host } ) => {
		await together( { owner , browser , host , isReadable } , "Vic" , async ( { mine , theirs , other } ) => {
			const dataOf = () => run( mine , () => host.docs.get( "cards" , "whole" ).then( ( { data } ) => data ) );
			await make( mine , "whole" );
			await answering( owner , "yes" , () => share( mine , "whole" , [ { account: other , can: "change" } ] ) );
			await dataOf();
			await read( theirs , "whole" );
			await goAway( owner );
			await run( mine , () => host.docs.replace( "cards" , "whole" , { title: "Mine" , lines: [] } ).then( () => "" ) );
			await run( theirs , () => host.docs.set( "cards" , "whole" , { note: "Theirs" } ).then( () => "" ) );
			await comeBack( owner );
			await isSent( owner );
			await goAway( owner );
			expect( await dataOf() ).toEqual( { title: "Mine" , lines: [] , note: "Theirs" } );
			await comeBack( owner );
		});
	});

	test( "files and calls wait too" , async ( { owner , host } ) => {
		await settle( owner , "cards" , usual( isReadable ) );
		const frame = await openApp( owner , host );
		expect( await make( frame , "with-file" ) ).toBe( "" );
		await goAway( owner );
		expect( await make( frame , "new-here" ) ).toBe( "" );
		await frame.evaluate( () => {
			window.puts = [];
			for ( const id of [ "with-file" , "new-here" ] ) host.files.put( "cards" , id , new File( [ `for ${id}` ] , "a.txt" , { type: "text/plain" } ) ).then( () => window.puts.push( id ) , ( error ) => window.puts.push( error.code ?? String( error ) ) );
		});
		const start = ( more ) => run( frame , ( more ) => host.start( "lambdas/echo" , { note: "later" } , more ) , more );
		expect( await start( { later: true } ) ).toBe( null );
		expect( await start( {} ) ).toMatch( /^(offline|unreachable)$/ );
		const withDocs = await run( frame , () => host.start( "lambdas/docs" , { requests: [] } , { later: true , docs: [ { collection: "cards" , ids: [ "with-file" ] } ] } ) );
		expect( withDocs ).toBe( isReadable ? null : "cannot_wait" );
		await expect( owner.locator( "#waiting-line" ) ).toContainText( isReadable ? ": 3" : ": 2" );
		await owner.waitForTimeout( 500 );
		expect( await frame.evaluate( () => window.puts ) ).toEqual( [] );
		await comeBack( owner );
		await isSent( owner );
		await expect.poll( () => frame.evaluate( () => [ ...window.puts ].sort() ) , { timeout: 20_000 } ).toEqual( [ "new-here" , "with-file" ] );
		await expect.poll( () => owner.evaluate( async () => ( await Transport.send( "jobs.list" ) ).items.filter( ( { lambda } ) => lambda.endsWith( "lambdas/echo" ) ).length ) ).toBe( 1 );
		if ( isReadable ) await expect.poll( () => owner.evaluate( async () => ( await Transport.send( "jobs.list" ) ).items.filter( ( { lambda } ) => lambda.endsWith( "lambdas/docs" ) ).map( ( { state } ) => state ) ) , { timeout: 15_000 } ).toEqual( [ "finished" ] );
	});

	test( "one that waited too long is shown first" , async ( { owner , host } ) => {
		await settle( owner , "cards" , usual( isReadable ) );
		const frame = await openApp( owner , host );
		await make( frame , "ancient" );
		await goAway( owner );
		await add( frame , "ancient" );
		// It was sent once, and nobody heard whether it arrived, a hundred days ago.
		await owner.evaluate( async () => {
			const [ entry ] = Waiting.entries.values();
			Object.assign( entry , { wasSent: true , sentAt: Date.now() - 100 * 24 * 60 * 60 * 1000 } );
			await Waiting.write( entry );
		});
		await comeBack( owner );
		await expect.poll( () => states( owner ) , { timeout: 15_000 } ).toEqual( [ "old" ] );
		await owner.locator( "#waiting-line" ).click();
		await owner.locator( "#waiting-list" ).getByRole( "button" , { name: "Save it again" } ).click();
		await expect.poll( () => states( owner ) , { timeout: 15_000 } ).toEqual( [] );
		expect( await number( frame , "ancient" ) ).toBe( 1 );
	});

	test( "saving is as fast as without it" , async ( { owner , host } ) => {
		await settle( owner , "cards" , usual( isReadable ) );
		const frame = await openApp( owner , host );
		await make( frame , "fast" );
		const time = () => frame.evaluate( async () => {
			const times = [];
			for ( let at = 0; at < 60; at++ ) {
				const start = performance.now();
				await host.docs.set( "cards" , "fast" , { title: `${at}` } );
				times.push( performance.now() - start );
			}
			return times.sort( ( one , other ) => one - other )[ 30 ];
		});
		await time();
		const kept = await time();
		await owner.evaluate( () => { Waiting.takes = () => false; } );
		const plain = await time();
		console.log( `a save takes ${kept.toFixed( 1 )} ms, and ${plain.toFixed( 1 )} ms without writing it down` );
		expect( kept ).toBeLessThan( plain + 10 );
	});

	test( "a collection can forbid it" , async ( { owner , host } ) => {
		await settle( owner , "cards" , usual( isReadable , "offline: read" ) );
		let frame = await openApp( owner , host );
		await make( frame , "only" );
		await read( frame , "only" );
		await goAway( owner );
		expect( await read( frame , "only" ) ).toBe( "only" );
		expect( await set( frame , "only" , "No" ) ).toMatch( /^(offline|unreachable)$/ );
		await comeBack( owner );
		await settle( owner , "cards" , usual( isReadable , "offline: \"off\"" ) );
		frame = await openApp( owner , host );
		expect( await read( frame , "only" ) ).toBe( "only" );
		await goAway( owner );
		expect( await read( frame , "only" ) ).toMatch( /^(offline|unreachable)$/ );
		expect( await set( frame , "only" , "No" ) ).toMatch( /^(offline|unreachable)$/ );
		await comeBack( owner );
		expect( await read( frame , "only" ) ).toBe( "only" );
		await settle( owner , "cards" , usual( isReadable ) );
	});

	test( "a right that ended, and a session that ended" , async ( { owner , browser , host } ) => {
		test.slow();
		await together( { owner , browser , host , isReadable } , "Ida" , async ( { page , mine , theirs , other } ) => {
			await make( mine , "ended" );
			await answering( owner , "yes" , () => share( mine , "ended" , [ { account: other , can: "change" } ] ) );
			await make( theirs , "own" );
			await read( theirs , "ended" );
			await goAway( page );
			await set( theirs , "ended" , "What Ida wrote" );
			await set( theirs , "own" , "Still fine" );
			await share( mine , "ended" , [ { account: other , can: "read" } ] );
			await comeBack( page );
			await expect.poll( () => states( page ) , { timeout: 20_000 } ).toEqual( [ "refused" ] );
			expect( await read( theirs , "own" ) ).toBe( "Still fine" );
			expect( await read( mine , "ended" ) ).toBe( "ended" );
			// What they wrote can be taken elsewhere, or sent once it is allowed again.
			expect( await page.evaluate( () => WaitingPanel.textOf( [ ...Waiting.entries.values() ][ 0 ] ) ) ).toContain( "What Ida wrote" );
			await share( mine , "ended" , [ { account: other , can: "change" } ] );
			await page.locator( "#waiting-line" ).click();
			await page.locator( "#waiting-list" ).getByRole( "button" , { name: "Try again" } ).click();
			await expect.poll( () => states( page ) , { timeout: 20_000 } ).toEqual( [] );
			expect( await read( mine , "ended" ) ).toBe( "What Ida wrote" );
		});

		const frame = await openApp( owner , host );
		await read( frame , "ended" );
		await goAway( owner );
		expect( await add( frame , "ended" ) ).toBe( 1 );
		await owner.context().clearCookies();
		await comeBack( owner );
		await owner.waitForTimeout( 1000 );
		await signIn( owner , await host.link() );
		await isOpen( owner );
		const again = await openApp( owner , host );
		await expect.poll( () => number( again , "ended" ) , { timeout: 15_000 } ).toBe( 1 );
	});

	test( "three people change the same at random" , async ( { owner , browser , host } ) => {
		test.setTimeout( 600_000 );
		await together( { owner , browser , host , isReadable } , "Ola" , async ( { page , mine , theirs , other } ) => {
			const link = await invite( owner , host );
			await another( browser , async ( third ) => {
				await join( third , link , "Uwe" );
				await isOpen( third );
				await owner.evaluate( () => Letting.vouch() );
				const frame = await openApp( third , host );
				if ( isReadable ) await allow( third );
				const uwe = await third.evaluate( () => Page.current.me.id );
				mine = await openApp( owner , host );
				const ids = [ "r0" , "r1" , "r2" , "r3" , "r4" , "r5" , "x0" , "x1" ];
				for ( const id of ids ) {
					await run( mine , ( id ) => host.docs.create( "cards" , { title: id , lines: [] , n: 0 , a: 0 , b: 0 } , { id } ) , id );
					const give = () => share( mine , id , [ { account: other , can: "change" } , { account: uwe , can: "change" } ] );
					await ( id === "r0" ? answering( owner , "yes" , give ) : give() );
				}
				const all = [ [ owner , mine ] , [ page , theirs ] , [ third , frame ] ];
				for ( const [ page , frame ] of all ) {
					await run( frame , () => host.docs.list( "cards" ) );
					await page.evaluate( () => { Waiting.SPREAD = 0; } );
				}
				const random = randomly( isReadable ? 11 : 7 );
				const asked = [];
				let [ sum , lines , rows ] = [ 0 , [] , 0 ];
				const ROUNDS = 14;
				for ( let round = 0; round < ROUNDS; round++ ) {
					const away = all.filter( () => random( 3 ) > 0 );
					// Of docs that the host can read, a browser has what it looked at.
					for ( const [ , frame ] of all ) await run( frame , () => host.docs.list( "cards" ) );
					for ( const [ page ] of away ) await goAway( page );
					const done = await Promise.all( all.map( ( [ , frame ] , who ) => {
						const steps = Array.from( { length: 48 } , ( _ , at ) => [ random( 6 ) , random( 10 ) , `${round}-${who}-${at}` ] );
						return frame.evaluate( async ( steps ) => {
							const [ lines , codes ] = [ [] , [] ];
							let sum = 0;
							for ( const [ doc , kind , name ] of steps ) {
								const id = `r${doc}`;
								try {
									if ( kind < 3 ) {
										await host.docs.addToNumber( "cards" , id , "n" , kind + 1 );
										sum += kind + 1;
									} else if ( kind < 5 ) {
										await host.docs.addToList( "cards" , id , "lines" , [ name ] );
										lines.push( name );
									} else if ( kind < 9 ) {
										await host.docs.set( "cards" , id , { [ [ "a" , "b" , "title" ][ kind % 3 ] ]: name } );
									} else {
										await host.docs.set( "cards" , `x${doc % 2}` , { title: name } );
									}
								} catch ( error ) { codes.push( error.code ?? String( error ) ); }
							}
							return { sum , lines , codes };
						} , steps );
					}));
					for ( const one of done ) {
						expect( one.codes ).toEqual( [] );
						sum += one.sum;
						lines.push( ...one.lines );
						rows += 48;
					}
					for ( const [ page ] of away ) await comeBack( page );
					for ( const [ page ] of all ) await isSent( page );
					// Everybody answers what they are asked, the one way or the other.
					for ( const [ page ] of all ) {
						expect( new Set( await states( page ) ) ).toEqual( new Set( ( await states( page ) ).length > 0 ? [ "asks" ] : [] ) );
						const chosen = await page.evaluate( async ( [ isMine , isAll ] ) => {
							const found = [];
							while ( Waiting.entries.size > 0 && ( isAll || found.length < 3 ) ) {
								const [ entry ] = Waiting.entries.values();
								const [ question ] = entry.questions;
								const collection = Page.current.collections.find( ( { name } ) => name === "cards" );
								const valueIn = ( data ) => Fields.get( data , Fields.path( question.path , "path" ) )?.value;
								const now = valueIn( ( await Waiting.statesOf( Page.current , collection , [ question.id ] ) ).get( question.id ).data );
								await Waiting.choose( entry.once , question , isMine );
								// Both are there, or were once.
								const all = await Promise.all( [ "docs.get" , "docs.copies" ].map( ( verb ) => Docs.answer( Page.current , { verb , input: { collection: "cards" , id: question.id } } ) ) );
								const docs = all.flatMap( ( { result } ) => result.items ?? [ result ] );
								const values = docs.map( ( { data } ) => valueIn( data ) );
								found.push( { about: `${question.id} ${question.path}` , missing: [ question.mine?.value , now ].filter( ( value ) => value !== undefined && !values.includes( value ) ) , isRight: values[ 0 ] === ( isMine ? question.mine?.value : now ) } );
							}
							return found;
						} , [ random( 2 ) === 0 , round % 4 === 3 || round === ROUNDS - 1 ] );
						asked.push( ...chosen );
					}
				}
				expect( rows ).toBeGreaterThan( 2000 );
				const seen = [];
				for ( const [ page , frame ] of all ) {
					expect( await states( page ) ).toEqual( [] );
					seen.push( await run( frame , ( ids ) => Promise.all( ids.map( ( id ) => host.docs.get( "cards" , id ).then( ( { revision , data } ) => ( { revision , data } ) ) ) ) , ids ) );
				}
				expect( seen[ 1 ] ).toEqual( seen[ 0 ] );
				expect( seen[ 2 ] ).toEqual( seen[ 0 ] );
				expect( seen[ 0 ].reduce( ( all , { data } ) => all + data.n , 0 ) ).toBe( sum );
				expect( seen[ 0 ].flatMap( ( { data } ) => data.lines ).sort() ).toEqual( lines.sort() );
				console.log( `${rows} changes, ${asked.length} questions` );
				expect( asked.length ).toBeGreaterThan( 20 );

				expect( asked.filter( ( { missing , isRight } ) => missing.length > 0 || !isRight ) ).toEqual( [] );
			});
		});
	});
}
