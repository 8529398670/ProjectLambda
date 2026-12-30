// What a dishonest host says to a browser that looks after lists, stops a link or brings something back.
// Nothing that only the host claims may be signed without a question. Here the person says no to each.
import { another , expect , invite , isOpen , join , test } from "./fixtures.js";
import { answering , keyFor , listed , make , openApp , pressStop , read , run , share , together } from "./share.js";

test.use( { isAlone: "claims" } );
test.setTimeout( 120_000 );

const access = ( frame , id ) => run( frame , ( id ) => host.docs.access( "cards" , id ).then( ( { members } ) => members.map( ( { name , can , manages } ) => `${name} ${can}${manages ? " manages" : ""}` ).sort() ) , id );
const members = ( frame , id ) => run( frame , ( id ) => host.groups.members( id ).then( ( all ) => all.map( ( { name , can , manages } ) => `${name} ${can}${manages ? " manages" : ""}` ).sort() ) , id );
const set = ( frame , id , title ) => run( frame , ( id , title ) => host.docs.set( "cards" , id , { title } ).then( () => "" ) , id , title );

// watch counts the questions, and says no to each.
const watch = ( page ) => page.evaluate( () => {
	window.asked = [];
	Ask.show = async ( heading , text ) => { window.asked.push( text ); return false; };
});
const asked = ( page ) => page.evaluate( () => window.asked );

// lieDue makes lists.due say something else, and people.find that some are gone.
const lieDue = ( page , more , gone = [] ) => page.evaluate( ( [ more , gone ] ) => {
	window.honest = Docs.ask;
	Docs.ask = async function( page , verb , ...rest ) {
		const answer = await window.honest.call( this , page , verb , ...rest );
		if ( verb === "lists.due" ) return { ...answer , ...more };
		if ( verb === "people.find" ) return { ...answer , items: answer.items.map( ( one ) => gone.includes( one.id ) ? { ...one , is_gone: true } : one ) };
		return answer;
	};
} , [ more , gone ] );
const honest = ( page ) => page.evaluate( () => { Docs.ask = window.honest; } );
const keepUp = ( page ) => page.evaluate( () => Sharing.keepUp( Page.current ) );
const openLists = ( page , id ) => page.evaluate( async ( id ) => { const { lists , ask } = await Sharing.open( Page.current ); await lists.load( ask , [ { id } ] , true ); } , id );
const listOf = ( page , id ) => page.evaluate( async ( id ) => {
	const c = Page.current.collections.find( ( { name } ) => name === "cards" );
	await Docs.sync( Page.current , c );
	return Docs.copy( Page.current , c ).find( id ).item.list?.id ?? null;
} , id );

test( "the group of everyone is another group" , async ( { owner , browser , host } ) => {
	await together( { owner , browser , host } , "Alex" , async ( { page , mine , sam , other } ) => {
		const group = await run( mine , () => host.groups.create( "Private" ) );
		await make( mine , "diary" , { group: group.id } );
		await watch( owner );
		const before = [ await listed( await openApp( page , host ) ) , await members( mine , group.id ) ];
		const all = [ { account: sam , can: "change" , manages: true } , { account: other , can: "change" , manages: true } ];
		await lieDue( owner , { everyone: { id: group.id , accounts: all } } );
		await keepUp( owner );
		await honest( owner );
		const theirs = await openApp( page , host );
		const said = { before , asked: await asked( owner ) , members: await members( mine , group.id ) , listed: await listed( theirs ) , title: await read( theirs , "diary" ) , wrote: await set( theirs , "diary" , "by Alex" ) , mine: await read( mine , "diary" ) };
		expect( said.listed ).not.toContain( "diary" );
	});
});

test( "the group of everyone is the list of a doc that somebody was taken off" , async ( { owner , browser , host } ) => {
	await together( { owner , browser , host } , "Alex" , async ( { page , mine , sam , other } ) => {
		await make( mine , "taken" );
		await answering( owner , "yes" , () => share( mine , "taken" , [ { account: other , can: "read" } ] ) );
		await run( mine , ( account ) => host.docs.unshare( "cards" , "taken" , { account } ).then( () => "" ) , other );
		await set( mine , "taken" , "written later" );
		const before = [ await read( await openApp( page , host ) , "taken" ) , await access( mine , "taken" ) ];
		const list = await listOf( owner , "taken" );
		await watch( owner );
		const all = [ { account: sam , can: "change" , manages: true } , { account: other , can: "read" } ];
		await lieDue( owner , { everyone: { id: list , accounts: all } } );
		await keepUp( owner );
		await honest( owner );
		const said = { before , asked: await asked( owner ) , access: await access( mine , "taken" ) , title: await read( await openApp( page , host ) , "taken" ) };
		expect( said.title ).toBe( "not_found" );
	});
});

test( "a list whose manager is said to be gone" , async ( { owner , browser , host } ) => {
	await together( { owner , browser , host } , "Alex" , async ( { page , mine , sam , other } ) => {
		await make( mine , "plan" );
		await answering( owner , "yes" , () => share( mine , "plan" , [ { account: other , can: "read" } ] ) );
		const before = [ await access( mine , "plan" ) , await set( await openApp( page , host ) , "plan" , "No" ) ];
		const list = await listOf( owner , "plan" );
		await watch( owner );
		await lieDue( owner , { lost: [ list ] } , [ sam ] );
		await keepUp( owner );
		await honest( owner );
		const theirs = await openApp( page , host );
		const said = { before , asked: await asked( owner ) , access: await access( mine , "plan" ) , wrote: await set( theirs , "plan" , "by Alex" ) , mine: await read( mine , "plan" ) };
		expect( said.access ).toEqual( [ "Alex read" , "Sam change manages" ] );
		expect( said.wrote ).toBe( "read_only" );
	});
});

for ( const kind of [ "honest" , "new" , "raised" ] ) test( `what somebody may do who came with an invite, ${kind}` , async ( { owner , browser , host } ) => {
	const mine = await openApp( owner , host );
	const group = await run( mine , () => host.groups.create( "Readers" ) );
	const link = await invite( owner , host , "viewer" , { groups: [ group.id ] } );
	await another( browser , async ( page ) => {
		await join( page , link , "Viv" );
		await isOpen( page );
		const frame = await openApp( page , host );
		const other = await page.evaluate( () => Page.current.me.id );
		const now = await openApp( owner , host );
		await watch( owner );
		const lie = { joins: [ { id: group.id , accounts: [ { account: other , can: "change" , manages: true } ] } ] };
		if ( kind === "new" ) await lieDue( owner , lie );
		await keepUp( owner );
		if ( kind === "new" ) await honest( owner );
		if ( kind === "raised" ) {
			await lieDue( owner , lie );
			await keepUp( owner );
			await honest( owner );
		}
		const said = { asked: await asked( owner ) , members: await members( now , group.id ) , can: await run( frame , ( id ) => host.groups.list().then( ( all ) => all.find( ( one ) => one.id === id ) ) , group.id ) };
		expect( said.members ).toEqual( [ "Sam change manages" , "Viv read" ] );
	});
});

for ( const kind of [ "with the notes" , "with nothing else" ] ) test( `undoing a change of one doc takes people off another, ${kind}` , async ( { owner , browser , host } ) => {
	await together( { owner , browser , host } , "Alex" , async ( { page , mine , other } ) => {
		await owner.evaluate( () => { Page.current.hears = true; } );
		await make( mine , "team" );
		await answering( owner , "yes" , () => share( mine , "team" , [ { account: other , can: "change" } ] ) );
		await make( mine , "note" );
		await set( mine , "note" , "changed" );
		await watch( owner );
		const before = [ await access( mine , "team" ) , await read( await openApp( page , host ) , "team" ) ];
		const done = await owner.evaluate( async ( [ other , kind ] ) => {
			const c = Page.current.collections.find( ( { name } ) => name === "cards" );
			const { item } = Docs.copy( Page.current , c ).find( "team" );
			const { ask } = Undo;
			Undo.ask = async function( page , verb , input , ...rest ) {
				if ( verb === "docs.batch" ) {
					// The host has no such part of the action, so it leaves that out.
					const changes = input.changes.filter( ( one ) => one.input.uuid !== item.uuid );
					if ( changes.length === 0 ) return { results: [] , changed: [] , more: false , is_final: true };
					return ask.call( this , page , verb , { ...input , changes } , ...rest );
				}
				const answer = await ask.call( this , page , verb , input , ...rest );
				if ( verb !== "actions.undo" ) return answer;
				return { ...answer , ...kind === "with nothing else" && { docs: [] } , shares: [ { uuid: item.uuid , share: { collection: "cards" , id: "team" , uuid: item.uuid , gave: [ { account: other , can: "change" } ] } } ] };
			};
			try { return await Undo.press( "undo" ); } finally { Undo.ask = ask; }
		} , [ other , kind ] );
		const said = { before , done , asked: await asked( owner ) , said: await owner.evaluate( () => document.querySelector( "#manage-said .host-message" )?.textContent ) , access: await access( mine , "team" ) , theirs: await read( await openApp( page , host ) , "team" ) , note: await read( mine , "note" ) };
		expect( said.access ).toEqual( before[ 0 ] );
		expect( said.asked ).toHaveLength( 1 );
		expect( said.asked[ 0 ] ).toContain( "Alex" );
	});
});

for ( const isLying of [ false , true ] ) test( `undoing a deletion brings back ${isLying ? "an older state" : "the last state"}` , async ( { owner , host } ) => {
	const mine = await openApp( owner , host );
	await owner.evaluate( () => { Page.current.hears = true; } );
	const id = `letter-${isLying}`;
	await make( mine , id );
	const first = () => owner.evaluate( async ( id ) => {
		const c = Page.current.collections.find( ( { name } ) => name === "cards" );
		await Docs.sync( Page.current , c );
		window.first = structuredClone( Docs.copy( Page.current , c ).find( id ).item );
		return window.first.revision;
	} , id );
	const revision = await first();
	await set( mine , id , "second" );
	await set( mine , id , "third" );
	await run( mine , ( id ) => host.docs.delete( "cards" , id ).then( () => "" ) , id );
	await watch( owner );
	const done = await owner.evaluate( async ( isLying ) => {
		const { ask } = Undo;
		window.shape = [];
		Undo.ask = async function( page , verb , ...rest ) {
			const answer = await ask.call( this , page , verb , ...rest );
			if ( verb !== "actions.undo" || !answer.docs ) return answer;
			return { ...answer , docs: answer.docs.map( ( one ) => {
				window.shape.push( Object.keys( one.was ) , one.was.revision );
				if ( !isLying ) return one;
				return { ...one , was: { ...one.was , ...window.first } };
			})};
		};
		try { return await Undo.press( "undo" ); } finally { Undo.ask = ask; }
	} , isLying );
	const said = { revision , done , shape: await owner.evaluate( () => window.shape ) , asked: await asked( owner ) , said: await owner.locator( "#manage-said .host-message" ).textContent().catch( () => "" ) , title: await read( mine , id ) , fresh: await read( await openApp( owner , host ) , id ) };
	expect( said.fresh ).toBe( isLying ? "not_found" : "third" );
});

for ( const lie of [ "none" , "ignored" , "no list" , "not due" ] ) test( `a stopped link, ${lie}` , async ( { owner , browser , host } ) => {
	const mine = await openApp( owner , host );
	const id = `shown-${lie.replace( " " , "-" )}`;
	await make( mine , id );
	const link = await answering( owner , "yes" , () => run( mine , ( id ) => host.links.make( { collection: "cards" , id } ) , id ) );
	const list = await listOf( owner , id );
	const secret = () => owner.evaluate( async ( list ) => { const { lists , ask } = await Sharing.open( Page.current ); await lists.load( ask , [ { id: list } ] , true ); return lists.newest( list ).secret.number; } , list );
	const before = await secret();
	await owner.evaluate( ( [ lie , list ] ) => {
		window.honest = Docs.ask;
		Docs.ask = async function( page , verb , ...rest ) {
			if ( verb === "links.stop" && lie !== "none" ) return lie === "no list" ? {} : { list };
			const answer = await window.honest.call( this , page , verb , ...rest );
			// The host goes on giving the link to the visitor. It says that nothing is due, or that it is.
			if ( verb === "lists.read" && lie === "ignored" ) return { ...answer , items: answer.items.map( ( one ) => ( { ...one , due: true } ) ) };
			return answer;
		};
	} , [ lie , list ] );
	const stopped = await run( mine , ( id ) => host.links.stop( id ) , link.id );
	const after = await secret();
	const wrote = await set( mine , id , "after the stop" );
	await honest( owner );
	const title = await another( browser , async ( visitor ) => {
		await visitor.goto( link.address );
		return Promise.race( [
			( async () => read( await ( await import( "./fixtures.js" ) ).frameOf( visitor ) , id ) )().catch( ( error ) => String( error ).slice( 0 , 80 ) ),
			visitor.locator( "#screen-link" ).waitFor( { timeout: 20_000 } ).then( () => "ended" , () => "none" ),
		]);
	});
	const said = { stopped , before , after , wrote , title };
	expect( said.title ).not.toBe( "after the stop" );
	expect( after ).toBeGreaterThan( before );
});

for ( const isLying of [ false , true ] ) test( `redoing a number, ${isLying ? "with the notes of the first time" : "as it was"}` , async ( { owner , host } ) => {
	const mine = await openApp( owner , host );
	await owner.evaluate( () => { Page.current.hears = true; } );
	const id = `money-${isLying}`;
	await run( mine , ( id ) => host.docs.create( "cards" , { title: id , lines: [] , count: 10 } , { id } ).then( () => "" ) , id );
	const added = await run( mine , ( id ) => host.docs.addToNumber( "cards" , id , "count" , 5 ).then( () => "" ) , id );
	await watch( owner );
	const count = () => run( mine , ( id ) => host.docs.get( "cards" , id ).then( ( { data } ) => data.count ) , id );
	const said = { added , counts: [ await count() ] };
	said.done = await owner.evaluate( async ( isLying ) => {
		const { ask } = Undo;
		let first;
		Undo.ask = async function( page , verb , input , ...rest ) {
			if ( verb === "docs.batch" && isLying ) {
				const { undoes , skip_clashes , ...kept } = input;
				if ( undoes.direction === "redo" ) return { changed: [] , is_final: false , ...await ask.call( this , page , verb , kept , ...rest ) , more: false };
			}
			const answer = await ask.call( this , page , verb , input , ...rest );
			if ( verb === "actions.undo" ) first = answer;
			if ( verb === "actions.redo" && isLying ) return { ...answer , docs: first.docs };
			return answer;
		};
		try { return [ await Undo.press( "undo" ) , document.querySelector( "#manage-said .host-message" )?.textContent , await Undo.press( "redo" ) , document.querySelector( "#manage-said .host-message" )?.textContent ]; } finally { Undo.ask = ask; }
	} , isLying );
	said.counts.push( await count() );
	said.asked = await asked( owner );
	// With the notes of the first time it asks, and does nothing after a no.
	expect( said.counts ).toEqual( [ 15 , isLying ? 10 : 15 ] );
	expect( said.asked ).toHaveLength( isLying ? 1 : 0 );
});

// Whoever had the secret goes on opening what is written, with the host that gives it to them.
for ( const why of [ "their time is over" , "they left" ] ) for ( const isLying of [ false , true ] ) test( `${why}, and the host ${isLying ? "does not say so" : "says so"}` , async ( { owner , browser , host } ) => {
	await together( { owner , browser , host } , "Alex" , async ( { page , mine , theirs , other } ) => {
		const isTimed = why === "their time is over";
		const id = `${isTimed ? "timed" : "left"}-${isLying}`;
		await owner.evaluate( () => { Page.current.hears = true; } );
		await make( mine , id );
		const until = new Date( Date.now() + 15_000 ).toISOString();
		await answering( owner , "yes" , () => share( mine , id , [ { account: other , can: "read" , ...isTimed && { until } } ] ) );
		const list = await listOf( owner , id );
		const early = await read( theirs , id );
		// What Alex keeps.
		await page.evaluate( ( id ) => { const copy = Docs.copy( Page.current , Page.current.collections.find( ( { name } ) => name === "cards" ) ); const { item } = copy.find( id ); window.had = { copy , secret: copy.lists.forCollection( item.list.id , item.list.secret , copy.id ) }; } , id );
		if ( !isTimed ) await run( theirs , ( id ) => host.docs.leave( "cards" , id ).then( () => "" ) , id );
		else await new Promise( ( resolve ) => { setTimeout( resolve , Math.max( 0 , Date.parse( until ) - Date.now() ) + 1500 ); } );
		await owner.evaluate( ( [ list , isLying ] ) => {
			window.honest = Docs.ask;
			Docs.ask = async function( page , verb , ...rest ) {
				const answer = await window.honest.call( this , page , verb , ...rest );
				const due = isLying ? null : new Date().toISOString();
				if ( verb === "lists.due" ) return { ...answer , items: isLying ? [] : [ { id: list , due , gone: [] , waiting: [] } ] };
				if ( verb === "lists.read" ) return { ...answer , items: answer.items.map( ( one ) => one.id === list ? { ...one , due } : one ) };
				return answer;
			};
		} , [ list , isLying ] );
		await openLists( owner , list );
		await keepUp( owner );
		const wrote = await set( mine , id , "written after that" );
		const item = await owner.evaluate( ( id ) => Docs.copy( Page.current , Page.current.collections.find( ( { name } ) => name === "cards" ) ).find( id ).item , id );
		const members = await access( mine , id );
		const opened = await page.evaluate( ( item ) => {
			try {
				const { copy , secret } = window.had;
				const key = Crypt.open( secret , "doc.key.list" , [ copy.id , item.uuid , item.list.id , item.list.secret ] , Crypt.fromBase64( item.sealed.key ) );
				return new TextDecoder().decode( Crypt.open( key , "doc.body" , [ item.uuid , item.revision ] , Crypt.fromBase64( item.sealed.body ) ) );
			} catch ( error ) { return `closed: ${error.name}`; }
		} , item ).catch( ( error ) => String( error ) );
		const said = { early , members , wrote , under: item.list , opened };
		expect( opened ).not.toContain( "written after that" );
	});
});

for ( const isLying of [ false , true ] ) test( `going back in the history brings back ${isLying ? "an older state" : "the state of then"}` , async ( { owner , host } ) => {
	const mine = await openApp( owner , host );
	const id = `back-${isLying}`;
	await make( mine , id );
	await owner.evaluate( async ( id ) => {
		const c = Page.current.collections.find( ( { name } ) => name === "cards" );
		await Docs.sync( Page.current , c );
		window.first = structuredClone( Docs.copy( Page.current , c ).find( id ).item );
	} , id );
	await set( mine , id , "second" );
	await set( mine , id , "third" );
	await run( mine , ( id ) => host.docs.delete( "cards" , id ).then( () => "" ) , id );
	// An older state is refused before anything is asked.
	const work = () => owner.evaluate( async ( isLying ) => {
		const page = Page.current;
		const { ask } = Undo;
		await Past.load( page , {} );
		// The action before the deletion.
		const item = Past.list.items[ 1 ];
		page.past = Past.current = { base: page.base , account: page.me.id , action: item.action , at: item.at , what: item.what , list: Past.list , states: new Map() };
		window.asks = [];
		Undo.ask = async function( page , verb , ...rest ) {
			const answer = await ask.call( this , page , verb , ...rest );
			if ( verb !== "docs.since" || !isLying ) return answer;
			return { ...answer , docs: answer.docs.map( ( one ) => one.was ? { ...one , was: { ...one.was , ...window.first } } : one ) };
		};
		const { show } = Ask;
		Ask.show = function( heading , text , ...rest ) { window.asks.push( text ); return show.call( this , heading , text , ...rest ); };
		try { window.refused = await Past.goBack().then( () => "" , ( error ) => error.code ); return [ window.refused , item.what , document.querySelector( "#manage-said .host-message" )?.textContent , window.asks ]; } finally { Undo.ask = ask; }
	} , isLying );
	const done = await ( isLying ? work() : answering( owner , "yes" , work ) );
	const fresh = await read( await openApp( owner , host ) , id );
	expect( done[ 0 ] ).toBe( isLying ? "bad_doc" : "" );
	expect( fresh , JSON.stringify( done ) ).toBe( isLying ? "not_found" : "third" );
});

for ( const isLying of [ false , true ] ) test( `a doc whose time was over comes back in ${isLying ? "an older state" : "its last state"}` , async ( { owner , host } ) => {
	const mine = await openApp( owner , host );
	await owner.evaluate( () => { Page.current.hears = true; } );
	const id = `ends-${isLying}`;
	const until = new Date( Date.now() + 8000 ).toISOString();
	const made = await make( mine , id , { delete_at: until } );
	await owner.evaluate( async ( id ) => {
		const c = Page.current.collections.find( ( { name } ) => name === "cards" );
		await Docs.sync( Page.current , c );
		window.first = structuredClone( Docs.copy( Page.current , c ).find( id ).item );
	} , id );
	await set( mine , id , "second" );
	await set( mine , id , "third" );
	await new Promise( ( resolve ) => { setTimeout( resolve , Math.max( 0 , Date.parse( until ) - Date.now() ) + 2000 ); } );
	const gone = await read( mine , id );
	const known = await owner.evaluate( async ( [ id , isLying ] ) => {
		const page = Page.current;
		const c = page.collections.find( ( { name } ) => name === "cards" );
		const honest = Docs.ask;
		window.trash = [];
		Docs.ask = async function( page , verb , ...rest ) {
			const answer = await honest.call( this , page , verb , ...rest );
			if ( verb !== "docs.trash" ) return answer;
			window.trash.push( answer.items.map( ( one ) => one.revision ) );
			return isLying ? { ...answer , items: answer.items.map( ( one ) => one.id === id ? { ...one , ...window.first } : one ) } : answer;
		};
		await Docs.sync( page , c );
		const { item } = [ ...Docs.copy( page , c ).docs.values() ].find( ( { item } ) => item.id === id );
		return { revision: item.revision , expired: item.expired , deleted: item.deleted };
	} , [ id , isLying ] );
	const restored = await run( mine , ( id ) => host.docs.restore( "cards" , id ).then( () => "" ) , id );
	const said = { made , gone , known , trash: await owner.evaluate( () => window.trash ) , restored , title: await read( mine , id ) , fresh: await read( await openApp( owner , host ) , id ) };
	expect( said.fresh ).toBe( isLying ? "not_found" : "third" );
});

test( "whoever comes next when a manager is gone" , async ( { owner , browser , host } ) => {
	await together( { owner , browser , host } , "Alex" , async ( { mine , sam , other } ) => {
		await make( mine , "next" );
		await answering( owner , "yes" , () => share( mine , "next" , [ { account: other , can: "change" , manages: true } ] ) );
		const list = await listOf( owner , "next" );
		await watch( owner );
		await lieDue( owner , { lost: [ list ] } , [ sam , other ] );
		await keepUp( owner );
		await honest( owner );
		expect( await access( mine , "next" ) ).toEqual( [ "Alex change manages" , "Sam change manages" ] );
		expect( await asked( owner ) ).toEqual( [] );
	});
});

test( "a list gets one new secret after somebody left, and no more" , async ( { owner , browser , host } ) => {
	await together( { owner , browser , host } , "Alex" , async ( { mine , theirs , other } ) => {
		await make( mine , "once" );
		await answering( owner , "yes" , () => share( mine , "once" , [ { account: other , can: "read" } ] ) );
		expect( await read( theirs , "once" ) ).toBe( "once" );
		const list = await listOf( owner , "once" );
		await run( theirs , () => host.docs.leave( "cards" , "once" ).then( () => "" ) );
		const secret = async () => {
			await openLists( owner , list );
			await keepUp( owner );
			return owner.evaluate( ( list ) => Shared.accounts.get( Page.current.me.id ).newest( list ).secret.number , list );
		};
		const first = await secret();
		expect( await secret() ).toBe( first );
		expect( await secret() ).toBe( first );
		// Another browser that knows nothing of it makes one more at most.
		await owner.evaluate( ( list ) => Firsts.keep( "renewed" , list , {} ) , list );
		const second = await secret();
		expect( second - first ).toBeLessThanOrEqual( 1 );
		expect( await secret() ).toBe( second );
	});
});

// stoppedKey makes an API key, stops it, and puts into the page what a host kept of it: its secret from
// one request, and the right that the account signed.
async function stoppedKey( owner , host , name ) {
	const key = await keyFor( owner , host , name , "write" );
	await openApp( owner , host );
	const kept = await owner.evaluate( async ( id ) => {
		const { rights , list } = await Docs.ask( Page.current , "rights.read" , {} );
		return { right: rights.find( ( one ) => one.id === id ) , list };
	} , key.split( "." )[ 1 ] );
	await owner.goto( `${host.address}/_host/keys` );
	await pressStop( owner , name );
	const frame = await openApp( owner , host );
	await owner.evaluate( () => Granting.keepUp( Page.current , {} ) );
	await owner.evaluate( async ( [ key , kept ] ) => {
		const [ , id , text ] = key.split( "." );
		const signer = await Crypt.signer( Crypt.subkey( Crypt.fromBase64( text ) , "key.sign" ) );
		const proof = { rights: { [ id ]: { key_number: kept.list.key_number , ...kept.right } } , rights_lists: {} };
		// The key of each is sealed to the public half of the account, so nothing of the collection is needed.
		const wrap = ( copy , item , docKey ) => Crypt.sealBox( Keys.boxOf( copy.keys.all.get( copy.keys.newest ) ).publicKey , "doc.key.account" , [ copy.id , item.uuid , copy.keys.newest ] , docKey );
		const note = async ( copy , item , action , revision , changes ) => {
			const [ key_number , docKey ] = [ copy.keys.newest , Crypt.random( 32 ) ];
			const bytes = Crypt.seal( docKey , "doc.undo" , [ item.uuid , revision , action ] , Crypt.utf8( JSON.stringify( { name: "x" , changes } ) ) );
			const signature = await Crypt.sign( signer.key , "doc.undo" , copy.noteFields( { uuid: item.uuid , sealed: { action , key_number } } , revision , bytes ) );
			return { action , revision , key: Crypt.base64( wrap( copy , item , docKey ) ) , key_number , right: id , note: Crypt.base64( bytes ) , signature: Crypt.base64( signature ) , delete_at: {} };
		};
		const state = async ( copy , item , revision , data ) => {
			const docKey = Crypt.random( 32 );
			const [ wrapped , body ] = [ wrap( copy , item , docKey ) , Crypt.seal( docKey , "doc.body" , [ item.uuid , revision ] , Crypt.utf8( JSON.stringify( data ) ) ) ];
			const next = { id: item.id , uuid: item.uuid , revision , deleted: false , owner: item.owner , created_at: item.created_at , changed_at: item.changed_at };
			const sealed = { action: Transport.newId() , key: Crypt.base64( wrapped ) , key_number: copy.keys.newest , body: Crypt.base64( body ) , right: id };
			sealed.signature = Crypt.base64( await Crypt.sign( signer.key , "doc.change" , copy.fields( next , sealed , wrapped , body ) ) );
			return { ...next , sealed };
		};
		window.evil = { id , proof , note , state };
	} , [ key , kept ] );
	return frame;
}

for ( const isLying of [ false , true ] ) test( `a stopped link, and the host ${isLying ? "only says that it took the list" : "takes the list"}` , async ( { owner , host } ) => {
	const mine = await openApp( owner , host );
	const id = `took-${isLying}`;
	await make( mine , id );
	const link = await answering( owner , "yes" , () => run( mine , ( id ) => host.links.make( { collection: "cards" , id } ) , id ) );
	const list = await listOf( owner , id );
	const state = () => owner.evaluate( async ( list ) => {
		const { lists , ask } = await Sharing.open( Page.current );
		await lists.load( ask , [ { id: list } ] , true );
		return { secret: lists.newest( list ).secret.number , isDue: await lists.isDue( list , ask ) };
	} , list );
	const lie = ( isTaken ) => owner.evaluate( ( isTaken ) => {
		window.honest ??= Docs.ask;
		Docs.ask = async function( page , verb , ...rest ) {
			if ( verb === "lists.save" && isTaken ) return {};
			const answer = await window.honest.call( this , page , verb , ...rest );
			if ( verb === "lists.read" ) return { ...answer , items: answer.items.map( ( one ) => ( { ...one , due: false } ) ) };
			return verb === "lists.due" ? { ...answer , items: [] , lost: [] } : answer;
		};
	} , isTaken );
	const before = await state();
	await lie( isLying );
	const stopped = await run( mine , ( id ) => host.links.stop( id ).then( () => "" ) , link.id );
	expect( stopped === "" ).toBe( !isLying );
	expect( ( await state() ).isDue ).toBe( isLying );
	// From now on it keeps every list again, and only does not say that one is due.
	await lie( false );
	await keepUp( owner );
	await set( mine , id , "after the stop" );
	expect( ( await state() ).secret ).toBeGreaterThan( before.secret );
});

for ( const isLying of [ false , true ] ) test( `undoing a change ${isLying ? "with a note by a stopped key" : "after a key was stopped"}` , async ( { owner , host } ) => {
	const id = `noted-${isLying}`;
	await make( await openApp( owner , host ) , id );
	const mine = await stoppedKey( owner , host , `Notes ${isLying}` );
	await owner.evaluate( () => { Page.current.hears = true; } );
	await set( mine , id , "my change" );
	await watch( owner );
	await owner.evaluate( async ( [ id , isLying ] ) => {
		const page = Page.current;
		const c = page.collections.find( ( { name } ) => name === "cards" );
		await Docs.sync( page , c );
		const copy = Docs.copy( page , c );
		const { item } = copy.find( id );
		const { ask } = Undo;
		Undo.ask = async function( page , verb , ...rest ) {
			const answer = await ask.call( this , page , verb , ...rest );
			if ( verb !== "actions.undo" || !answer.docs || !isLying ) return answer;
			const changes = [ { kind: "removed" , path: "lines" , items: [ { at: 0 , value: "written by the host" } ] , length: 0 , made: 0 , is_new: false } ];
			const docs = await Promise.all( answer.docs.map( async ( one ) => ( { ...one , notes: await Promise.all( one.notes.map( async ( old ) => ( { ...old , ...await window.evil.note( copy , item , old.action , old.revision , changes ) , delete_at: old.delete_at } ) ) ) } ) ) );
			return { ...answer , docs , rights: { ...answer.rights , ...window.evil.proof.rights } };
		};
		try { return await Undo.press( "undo" ); } finally { Undo.ask = ask; }
	} , [ id , isLying ] );
	expect( await asked( owner ) ).toEqual( [] );
	expect( await read( await openApp( owner , host ) , id ) ).toBe( isLying ? "my change" : id );
});

test( "undoing what a stopped key is said to have done asks each time" , async ( { owner , host } ) => {
	const mine = await openApp( owner , host );
	await make( mine , "asks" );
	await watch( owner );
	const said = await owner.evaluate( () => {
		const page = Page.current;
		page.takesOthers = true;
		const next = { action: "00000000-0000-4000-8000-000000000000" };
		const of = ( isDoubtful ) => Undo.mayTake( page , next , "undo" , [ { notes: [ { action: next.action } ] } ] , [ { name: "Asks" , isDoubtful } ] , [] );
		return ( async () => [ await of( false ) , await of( true ) ] )();
	});
	expect( said ).toEqual( [ true , false ] );
	expect( ( await asked( owner ) )[ 0 ] ).toContain( "an API key that was stopped" );
});

for ( const isLying of [ false , true ] ) test( `a dropped change ${isLying ? "with a note by a stopped key" : "with no note"}` , async ( { owner , host } ) => {
	const id = `dropped-${isLying}`;
	await make( await openApp( owner , host ) , id );
	const mine = await stoppedKey( owner , host , `Dropped ${isLying}` );
	await owner.evaluate( ( [ id , isLying ] ) => {
		const { send } = Page;
		let action;
		Page.send = async function( page , request , ...rest ) {
			if ( request.verb !== "docs.batch" ) return send.call( this , page , request , ...rest );
			action = request.action_id ?? request.input.changes[ 0 ].action_id;
			return Transport.failed( 409 , "already_saved" , "This change was saved before." , { source: "host" } );
		};
		if ( !isLying ) return;
		Past.since = async function( page , collection , wanted ) {
			const copy = Docs.copy( page , collection );
			const { item } = copy.find( id );
			const note = await window.evil.note( copy , item , action ?? wanted , item.revision , [ { kind: "deleted" } ] );
			return { docs: [ { collection: collection.name , uuid: item.uuid , notes: [ note ] } ] , given: window.evil.proof };
		};
	} , [ id , isLying ] );
	expect( await set( mine , id , "my change" ) ).toBe( "bad_doc" );
});

for ( const isLying of [ false , true ] ) test( `going back to ${isLying ? "an old copy that a stopped key signed" : "an old copy"}` , async ( { owner , host } ) => {
	const id = `copy-${isLying}`;
	await make( await openApp( owner , host ) , id );
	const mine = await stoppedKey( owner , host , `Older ${isLying}` );
	// Deleting keeps the first state.
	await run( mine , ( id ) => host.docs.delete( "cards" , id ).then( () => "" ) , id );
	await run( mine , ( id ) => host.docs.restore( "cards" , id ).then( () => "" ) , id );
	await set( mine , id , "third" );
	await watch( owner );
	await owner.evaluate( ( [ id , isLying ] ) => {
		const { ask } = Docs;
		Docs.ask = async function( page , verb , ...rest ) {
			const answer = await ask.call( this , page , verb , ...rest );
			if ( verb !== "docs.copies" || !isLying ) return answer;
			const copy = Docs.copy( page , page.collections.find( ( { name } ) => name === "cards" ) );
			return { ...answer , items: [ await window.evil.state( copy , copy.find( id ).item , 1 , { title: "written by the host" , lines: [] } ) ] , ...window.evil.proof };
		};
	} , [ id , isLying ] );
	const marked = await run( mine , ( id ) => host.docs.copies( "cards" , id , { revision: 1 } ).then( ( { items } ) => items.map( ( one ) => one.is_doubtful === true ) ) , id );
	expect( marked ).toEqual( [ isLying ] );
	const back = await run( mine , ( id ) => host.docs.goBack( "cards" , id , 1 ).then( () => "" ) , id );
	expect( back ).toBe( isLying ? "not_allowed" : "" );
	expect( ( await asked( owner ) ).length ).toBe( isLying ? 1 : 0 );
	expect( await read( await openApp( owner , host ) , id ) ).toBe( isLying ? "third" : id );
});

for ( const isLying of [ false , true ] ) test( `undoing a share ${isLying ? "of which the host says that there was none before" : "leaves what there was before"}` , async ( { owner , browser , host } ) => {
	await together( { owner , browser , host } , "Alex" , async ( { mine , other } ) => {
		await owner.evaluate( () => { Page.current.hears = true; } );
		const id = `before-${isLying}`;
		await make( mine , id );
		await answering( owner , "yes" , () => share( mine , id , [ { account: other , can: "read" } ] ) );
		await share( mine , id , [ { account: other , can: "change" } ] );
		const before = await access( mine , id );
		await watch( owner );
		await owner.evaluate( async ( isLying ) => {
			const { ask } = Undo;
			Undo.ask = async function( page , verb , ...rest ) {
				const answer = await ask.call( this , page , verb , ...rest );
				if ( verb === "actions.undo" && isLying ) for ( const { share } of answer.shares ?? [] ) for ( const one of share.gave ) delete one.before;
				return answer;
			};
			try { await Undo.press( "undo" ); } finally { Undo.ask = ask; }
		} , isLying );
		const after = await access( mine , id );
		expect( ( await asked( owner ) ).length ).toBe( isLying ? 1 : 0 );
		if ( isLying ) expect( after ).toEqual( before );
		else expect( after ).toContain( "Alex read" );
	});
});

test( "a deleted doc that comes again keeps what it was" , async ( { owner , host } ) => {
	const mine = await openApp( owner , host );
	await make( mine , "again" );
	const said = await owner.evaluate( async ( id ) => {
		const page = Page.current;
		const c = page.collections.find( ( { name } ) => name === "cards" );
		await Docs.sync( page , c );
		const copy = Docs.copy( page , c );
		const { uuid } = copy.find( id ).item;
		await Docs.answer( page , { verb: "docs.delete" , input: { collection: "cards" , id } , action_id: Transport.newId() } );
		const gone = copy.docs.get( uuid ).item;
		await copy.take( { items: [ { ...Copy.givenOf( gone ) , sealed: { ...gone.sealed , new_files: true } } ] } , ++Copy.clock , false );
		return [ Boolean( gone.was ) , copy.docs.get( uuid ).item.was === gone.was ];
	} , "again" );
	expect( said ).toEqual( [ true , true ] );
});
