// The tests of sharing, for docs of both modes.
import { another , expect , frameOf , fromMenu , invite , isOpen , join , test } from "./fixtures.js";

const me = ( page ) => page.evaluate( () => Page.current.me.id );

export async function openApp( page , host ) {
	await page.goto( `${host.address}/test` );
	return frameOf( page );
}

// run calls the library in a page and gives what came out of it, or the code of the error.
export const run = ( frame , work , ...values ) => frame.evaluate( ( [ work , values ] ) => new Function( "values" , `return ( ${work} )( ...values )` )( values ).then( ( result ) => result ?? null , ( error ) => error.code ?? String( error ) ) , [ work.toString() , values ] );

export const make = ( frame , id , options = {} ) => run( frame , ( id , options ) => host.docs.create( "cards" , { title: id , lines: [] } , { id , ...options } ).then( () => "" ) , id , options );
const set = ( frame , id , title ) => run( frame , ( id , title ) => host.docs.set( "cards" , id , { title } ).then( () => "" ) , id , title );
export const read = ( frame , id ) => run( frame , ( id ) => host.docs.get( "cards" , id ).then( ( { data } ) => data.title ) , id );
export const listed = ( frame ) => run( frame , () => host.docs.list( "cards" ).then( ( docs ) => docs.map( ( { id } ) => id ).sort() ) );
export const share = ( frame , id , members ) => run( frame , ( id , members ) => host.docs.share( "cards" , id , members ).then( ( { members } ) => members.map( ( { name , can } ) => `${name} ${can}` ).sort() ) , id , members );

// answering says yes or no to the next question of the shell.
export async function answering( page , button , work ) {
	const done = work();
	// Without a question it would wait for ever. The answer can be here a moment before the click is.
	const early = done.then( ( result ) => new Promise( ( _ , reject ) => { setTimeout( () => reject( new Error( `nothing was asked, and it gave ${JSON.stringify( result )}` ) ) , 5000 ); } ) );
	early.catch( () => {} );
	await Promise.race( [ page.locator( `#ask-${button}` ).click() , early ] );
	return done;
}

// settle gives a collection other settings.
export const settle = ( owner , name , more ) => owner.evaluate( async ( [ name , more ] ) => {
	const { items } = await Transport.send( "collections.all" );
	// Another instance can have one with the same name. Tests are in the one that the host began with.
	const named = items.filter( ( one ) => one.name === name );
	const { id , instance , text } = named.find( ( one ) => one.instance.short_name === "home" ) ?? named[ 0 ];
	await Transport.send( "collections.save" , { id , instance: instance.id , base: text , text: `name: ${name}\n${more}\n` } );
} , [ name , more ] );

const usual = ( isReadable ) => `new_docs: {encryption: ${isReadable ? "host-readable" : "end-to-end"}}`;

// allow says that the host can read what somebody saves. Nothing is asked if another test on the same host
// did that before.
export async function allow( page ) {
	const isAsked = await page.evaluate( async () => {
		const found = await Docs.modeOf( Page.current , Docs.collection( Page.current , { collection: "cards" } ) );
		return !found.isReadable || !found.isNewest && !found.isSure;
	});
	const work = () => page.evaluate( () => Docs.allow( Page.current , Docs.collection( Page.current , { collection: "cards" } ) ) );
	await ( isAsked ? answering( page , "yes" , work ) : work() );
}

// together runs with the owner and somebody else, both in the app.
export async function together( { owner , browser , host , isReadable = false } , name , work ) {
	// Another test can have left other settings.
	await settle( owner , "cards" , usual( isReadable ) );
	const link = await invite( owner , host );
	await another( browser , async ( page ) => {
		await join( page , link , name );
		await isOpen( page );
		await owner.evaluate( () => Letting.vouch() );
		const [ mine , theirs ] = [ await openApp( owner , host ) , await openApp( page , host ) ];
		// Everybody says for themself whether the host can read what they save.
		if ( isReadable ) await allow( page );
		await work( { page , mine , theirs , sam: await me( owner ) , other: await me( page ) } );
	});
}

export function shareTests( isReadable ) {
	test( "an app shares a doc, and the person is asked once" , async ( { owner , browser , host } ) => {
		await together( { owner , browser , host , isReadable } , "Alex" , async ( { page , mine , theirs , sam , other } ) => {
			expect( await make( mine , "plan" ) ).toBe( "" );
			expect( await make( mine , "own" ) ).toBe( "" );
			expect( await listed( theirs ) ).toEqual( [] );
			const reading = [ { account: other , can: "read" } ];
			expect( await answering( owner , "no" , () => share( mine , "plan" , reading ) ) ).toBe( "not_allowed" );
			expect( await listed( theirs ) ).toEqual( [] );
			expect( await answering( owner , "yes" , () => share( mine , "plan" , reading ) ) ).toEqual( [ "Alex read" , "Sam change" ] );
			expect( await listed( theirs ) ).toEqual( [ "plan" ] );
			expect( await set( theirs , "plan" , "No" ) ).toBe( "read_only" );
			expect( await run( theirs , () => host.docs.get( "cards" , "plan" ).then( ( { can , owner } ) => [ can , owner ] ) ) ).toEqual( [ "read" , sam ] );
			expect( await share( theirs , "plan" , [ { account: other , can: "change" } ] ) ).toBe( "not_allowed" );

			expect( await share( mine , "plan" , [ { account: other , can: "add" } ] ) ).toEqual( [ "Alex add" , "Sam change" ] );
			expect( await set( theirs , "plan" , "No" ) ).toBe( "add_only" );
			expect( await run( theirs , () => host.docs.addToList( "cards" , "plan" , "lines" , [ "one" ] ).then( () => "" ) ) ).toBe( "" );
			await share( mine , "plan" , [ { account: other , can: "change" } ] );
			expect( await set( theirs , "plan" , "Theirs" ) ).toBe( "" );
			expect( await read( mine , "plan" ) ).toBe( "Theirs" );

			// Another one needs no question any more, and a new doc can be shared at once.
			expect( await make( mine , "new" , { share: [ { account: other , can: "change" } ] } ) ).toBe( "" );
			expect( await listed( theirs ) ).toEqual( [ "new" , "plan" ] );
			await theirs.evaluate( () => host.files.put( "cards" , "new" , new File( [ "both" ] , "a.txt" , { type: "text/plain" } ) ) );
			expect( await mine.evaluate( async () => ( await host.files.get( ( await host.files.list( "cards" , "new" ) )[ 0 ].id ) ).blob.text() ) ).toBe( "both" );

			expect( await run( theirs , () => host.docs.leave( "cards" , "new" ) ) ).toBeNull();
			expect( await listed( theirs ) ).toEqual( [ "plan" ] );
			expect( await run( mine , () => host.docs.leave( "cards" , "plan" ) ) ).toBe( "bad_list" );
			// Giving something away is asked each time.
			const give = () => run( mine , ( account ) => host.docs.give( "cards" , "plan" , account ) , other );
			expect( await answering( owner , "no" , give ) ).toBe( "not_allowed" );
			expect( await answering( owner , "yes" , give ) ).toBeNull();
			expect( await listed( mine ) ).toEqual( [ "new" , "own" ] );
			expect( await run( theirs , () => host.docs.access( "cards" , "plan" ).then( ( { owner , manages , members } ) => [ owner.name , manages , members.length ] ) ) ).toEqual( [ "Alex" , true , 1 ] );
			expect( await set( theirs , "plan" , "Mine now" ) ).toBe( "" );
			// It is still so in a tab that knows nothing.
			expect( await read( await openApp( page , host ) , "plan" ) ).toBe( "Mine now" );
			expect( await read( await openApp( owner , host ) , "plan" ) ).toBe( "not_found" );
		});
	});

	test( "docs that are there go into a group" , async ( { owner , browser , host } ) => {
		await together( { owner , browser , host , isReadable } , "Toni" , async ( { mine , theirs , other } ) => {
			const ids = [ "put-a" , "put-b" , "put-c" ];
			for ( const id of ids ) await make( mine , id );
			await answering( owner , "yes" , () => share( mine , "put-c" , [ { account: other , can: "read" } ] ) );
			const group = await run( mine , () => host.groups.create( "Board" ) );
			const put = ( frame , some ) => run( frame , ( ids , group ) => host.docs.putInGroup( "cards" , ids , group ) , some , group.id );
			expect( await put( mine , [ "put-a" , "nothing" ] ) ).toBe( "not_found" );
			expect( await put( mine , ids ) ).toBeNull();
			// Again it does nothing, and whoever had one in another way has it no more.
			expect( await put( mine , ids ) ).toBeNull();
			expect( await read( theirs , "put-c" ) ).toBe( "not_found" );
			expect( await put( theirs , [ "put-a" ] ) ).toBe( "bad_list" );
			await run( mine , ( id , account ) => host.groups.change( id , { account , can: "change" } ).then( () => "" ) , group.id , other );
			expect( ( await listed( theirs ) ).filter( ( id ) => id.startsWith( "put-" ) ) ).toEqual( ids );
			expect( await set( theirs , "put-a" , "Theirs" ) ).toBe( "" );
			expect( await read( mine , "put-a" ) ).toBe( "Theirs" );
			expect( await run( mine , () => host.docs.access( "cards" , "put-a" ).then( ( { members } ) => members.map( ( { name } ) => name ) ) ) ).toEqual( [ "Board" ] );
		});
	});

	test( "whoever is taken off has nothing of what comes after" , async ( { owner , browser , host } ) => {
		await together( { owner , browser , host , isReadable } , "Robin" , async ( { page , mine , theirs , other } ) => {
			await make( mine , "off" );
			await answering( owner , "yes" , () => share( mine , "off" , [ { account: other , can: "change" } ] ) );
			expect( await read( theirs , "off" ) ).toBe( "off" );
			expect( await run( mine , ( account ) => host.docs.unshare( "cards" , "off" , { account } ).then( ( { members } ) => members.length ) , other ) ).toBe( 1 );
			await set( mine , "off" , "secret" );
			expect( await read( theirs , "off" ) ).toBe( "not_found" );
			const again = await openApp( page , host );
			expect( await listed( again ) ).toEqual( [] );
			expect( await read( again , "off" ) ).toBe( "not_found" );
		});
	});

	test( "a group has whatever is put into it" , async ( { owner , browser , host } ) => {
		await together( { owner , browser , host , isReadable } , "Kim" , async ( { page , mine , theirs , sam , other } ) => {
			const group = await run( mine , () => host.groups.create( "Family" ) );
			expect( group.name ).toBe( "Family" );
			expect( await make( mine , "shopping" , { group: "Family" } ) ).toBe( "" );
			expect( await make( mine , "log" , { group: group.id , others_can: "add" } ) ).toBe( "" );
			expect( await make( mine , "rules" , { group: "Family" , others_can: "read" } ) ).toBe( "" );
			expect( await make( mine , "none" , { group: "Nobody" } ) ).toBe( "needs_group" );
			expect( await listed( theirs ) ).toEqual( [] );
			const added = await answering( owner , "yes" , () => run( mine , ( id , account ) => host.groups.change( id , { account , can: "change" } ).then( ( all ) => all.map( ( { name } ) => name ).sort() ) , group.id , other ) );
			expect( added ).toEqual( [ "Kim" , "Sam" ] );
			expect( await listed( theirs ) ).toEqual( [ "log" , "rules" , "shopping" ] );
			expect( await set( theirs , "shopping" , "Milk" ) ).toBe( "" );
			expect( await set( theirs , "log" , "No" ) ).toBe( "add_only" );
			expect( await set( theirs , "rules" , "No" ) ).toBe( "read_only" );
			// Whoever did not make the group with the app is asked before anything goes there.
			expect( await answering( page , "no" , () => make( theirs , "from-kim" , { group: "Family" } ) ) ).toBe( "not_allowed" );
			expect( await answering( page , "yes" , () => make( theirs , "from-kim" , { group: "Family" } ) ) ).toBe( "" );
			expect( await read( mine , "from-kim" ) ).toBe( "from-kim" );
			// Somebody more, beside the group.
			expect( await share( mine , "shopping" , [ { account: other , can: "read" } ] ) ).toEqual( [ "Family change" , "Kim read" , "Sam change" ] );
			expect( await set( theirs , "shopping" , "Bread" ) ).toBe( "" );

			expect( await run( theirs , () => host.groups.list().then( ( all ) => all.filter( ( one ) => !one.is_everyone ).map( ( { name , can , manages } ) => [ name , can , manages ] ) ) ) ).toEqual( [ [ "Family" , "change" , false ] ] );
			expect( await answering( page , "yes" , () => run( theirs , ( id ) => host.groups.rename( id , "Mine" ) , group.id ) ) ).toBe( "not_allowed" );
			expect( await run( mine , ( id ) => host.groups.rename( id , "House" ) , group.id ) ).toBeNull();
			expect( await run( theirs , () => host.people.find( "hous" ).then( ( all ) => all.map( ( { kind , name } ) => [ kind , name ] ) ) ) ).toEqual( [ [ "group" , "House" ] ] );
			expect( await run( mine , ( id ) => host.groups.delete( id ) , group.id ) ).toBe( "bad_list" );
			expect( await run( mine , ( id ) => host.groups.leave( id ) , group.id ) ).toBe( "bad_list" );
			// Their browser knew it under another name.
			expect( await answering( page , "yes" , () => run( theirs , ( id ) => host.groups.leave( id ) , group.id ) ) ).toBeNull();
			// The doc that is also shared with them by name stays.
			expect( await listed( theirs ) ).toEqual( [ "shopping" ] );
			expect( await set( theirs , "shopping" , "No" ) ).toBe( "read_only" );
			expect( await run( mine , ( id , account ) => host.groups.members( id ).then( ( all ) => all.map( ( one ) => one.account === account ) ) , group.id , sam ) ).toEqual( [ true ] );
		});
	});

	test( "the screens for a doc and for groups" , async ( { owner , browser , host } ) => {
		await together( { owner , browser , host , isReadable } , "Noor" , async ( { mine , theirs } ) => {
			await make( mine , "screen" );
			const closed = run( mine , () => host.share( "cards" , "screen" ) );
			const panel = owner.locator( "#sharing" );
			await expect( panel.locator( ".shell-row" ) ).toHaveCount( 1 );
			await panel.locator( "host-people input" ).fill( "noo" );
			await panel.locator( ".host-people-one" , { hasText: "Noor" } ).click();
			await panel.locator( ".shell-part-of select" ).first().selectOption( "read" );
			await panel.locator( ".btn-primary" ).click();
			await expect( panel.locator( ".shell-row" ) ).toHaveCount( 2 );
			expect( await set( theirs , "screen" , "No" ) ).toBe( "read_only" );
			await panel.locator( ".shell-row select" ).selectOption( "change" );
			await expect.poll( () => set( theirs , "screen" , "Yes" ) ).toBe( "" );
			await panel.locator( ".shell-row button" ).click();
			await expect( panel.locator( ".shell-row" ) ).toHaveCount( 1 );
			expect( await read( theirs , "screen" ) ).toBe( "not_found" );
			await owner.keyboard.press( "Escape" );
			expect( await closed ).toBeNull();

			await fromMenu( owner , "#bar-groups" );
			await expect( owner.locator( "#sharing-heading" ) ).toHaveText( "Groups" );
			await panel.locator( ".shell-part-of input" ).fill( "Team" );
			await panel.locator( ".btn-primary" ).click();
			await expect( owner.locator( "#sharing-heading" ) ).toHaveText( "Team" );
			await panel.locator( "host-people input" ).fill( "noor" );
			await panel.locator( ".host-people-one" , { hasText: "Noor" } ).click();
			await panel.locator( ".btn-primary" ).click();
			await expect( panel.locator( ".shell-row" ) ).toHaveCount( 2 );
			expect( await run( theirs , () => host.groups.list().then( ( all ) => all.map( ( { name } ) => name ) ) ) ).toContain( "Team" );
			await owner.keyboard.press( "Escape" );

			// The button of an app shows who has it.
			await mine.evaluate( () => Promise.all( [ [ "link" , { rel: "stylesheet" , href: "/_host/lib/pieces.css" } ] , [ "script" , { src: "/_host/lib/pieces.js" } ] ].map( ( [ tag , values ] ) => new Promise( ( resolve ) => {
				const element = Object.assign( document.createElement( tag ) , values );
				element.addEventListener( "load" , resolve );
				document.head.append( element );
			}))));
			await mine.evaluate( () => document.body.append( Object.assign( document.createElement( "host-share" ) , { id: "share" } ) ) );
			await mine.evaluate( () => { document.getElementById( "share" ).setAttribute( "collection" , "cards" ); document.getElementById( "share" ).setAttribute( "doc" , "screen" ); } );
			await mine.locator( "#share button" ).click();
			await expect( owner.locator( "#sharing-heading" ) ).toHaveText( "Who has this" );
			await panel.locator( "[data-close]" ).click();
			await expect( panel.locator( ".shell-row" ).first() ).toBeHidden();
		});
	});

	test( "everyone, and what the browser of a manager does by itself" , async ( { owner , browser , host } ) => {
		await together( { owner , browser , host , isReadable } , "Lin" , async ( { page , mine , theirs , other } ) => {
			const keepUp = ( page ) => page.evaluate( () => Sharing.keepUp( Page.current ) );
			await settle( owner , "cards" , `new_docs: {encryption: ${isReadable ? "host-readable" : "end-to-end"}, seen_by: everyone}` );
			let [ now , then ] = [ await openApp( owner , host ) , await openApp( page , host ) ];
			await keepUp( owner );
			// Each browser knew the collection as it was before, so each person is asked once. For docs that the
			// host can read it decides that by itself.
			const first = ( page , work ) => ( isReadable ? work() : answering( page , "yes" , work ) );
			expect( await first( owner , () => make( now , "wiki" ) ) ).toBe( "" );
			expect( await make( now , "board" , { others_can: "change" } ) ).toBe( "" );
			expect( await listed( then ) ).toEqual( [ "board" , "wiki" ] );
			expect( await set( then , "wiki" , "No" ) ).toBe( "read_only" );
			expect( await set( then , "board" , "Yes" ) ).toBe( "" );
			expect( await first( page , () => make( then , "theirs" ) ) ).toBe( "" );
			expect( await read( now , "theirs" ) ).toBe( "theirs" );
			const everyone = await run( now , () => host.groups.list().then( ( all ) => all.filter( ( one ) => one.is_everyone ).map( ( { name , members } ) => [ name , members ] ) ) );
			expect( everyone ).toEqual( [ [ "Everyone" , expect.any( Number ) ] ] );
			expect( ( await owner.evaluate( () => Docs.ask( Page.current , "lists.due" , {} ) ) ).everyone ).toBeUndefined();

			// Somebody leaves a group, and the next browser that manages it gives it a new secret.
			const { id } = await answering( owner , "yes" , () => run( now , ( account ) => host.groups.create( "Few" , [ { account , can: "read" } ] ) , other ) );
			await answering( page , "yes" , () => run( then , ( id ) => host.groups.leave( id ) , id ) );
			// Other tests of the same host can have left some.
			const due = () => owner.evaluate( ( id ) => Docs.ask( Page.current , "lists.due" , {} ).then( ( { items } ) => JSON.stringify( items ).includes( id ) ) , id );
			expect( await due() ).toBe( true );
			await keepUp( owner );
			expect( await due() ).toBe( false );
		});
	});

	test( "sharing is taken back, and shared docs have one history" , async ( { owner , browser , host } ) => {
		await together( { owner , browser , host , isReadable } , "Ira" , async ( { page , mine , theirs , other } ) => {
			const said = ( page ) => page.locator( "#manage-said .host-message" );
			const press = ( page , direction = "undo" ) => page.evaluate( ( direction ) => Undo.press( direction ) , direction );
			const access = () => run( mine , () => host.docs.access( "cards" , "both" ).then( ( { members } ) => members.map( ( { name , can } ) => `${name} ${can}` ).sort() ) );
			// A page that wants to know what changed is not loaded again.
			for ( const one of [ owner , page ] ) await one.evaluate( () => { Page.current.hears = true; } );
			await make( mine , "both" );
			await set( mine , "both" , "Before" );
			await answering( owner , "yes" , () => share( mine , "both" , [ { account: other , can: "read" } ] ) );
			await share( mine , "both" , [ { account: other , can: "change" } ] );
			expect( await set( theirs , "both" , "Theirs" ) ).toBe( "" );

			// One step back is what they could do before, and the next one takes them off.
			await press( owner );
			await expect( said( owner ) ).toHaveText( /^Undone: Theirs shared with Ira/ );
			await expect( said( owner ).locator( "button" ) ).toHaveCount( 0 );
			expect( await access() ).toEqual( [ "Ira read" , "Sam change" ] );
			expect( await set( theirs , "both" , "No" ) ).toBe( "read_only" );
			// What they did here cannot be taken back by them any more.
			await press( page );
			expect( await read( mine , "both" ) ).toBe( "Theirs" );
			await press( owner , "redo" );
			await expect( said( owner ) ).toHaveText( /nothing to redo/ );
			await press( owner );
			expect( await access() ).toEqual( [ "Sam change" ] );
			expect( await read( theirs , "both" ) ).toBe( "not_found" );

			// A group too.
			const group = await run( mine , ( account ) => host.groups.create( "Pair" , [ { account , can: "change" } ] ) , other );
			await press( owner );
			await expect( said( owner ) ).toHaveText( /^Undone: Ira added to Pair/ );
			expect( await run( mine , ( id ) => host.groups.members( id ).then( ( all ) => all.length ) , group.id ) ).toBe( 1 );

			await share( mine , "both" , [ { account: other , can: "change" } ] );
			await set( mine , "both" , "Shared" );
			expect( await set( theirs , "both" , "Second" ) ).toBe( "" );
			expect( await make( theirs , "alone" ) ).toBe( "" );
			const panel = owner.locator( "#history dialog" );
			await fromMenu( owner , "#bar-history" );
			const rows = panel.locator( ".shell-row" );
			await expect( rows.nth( 0 ) ).toContainText( "Second" );
			await expect( rows.nth( 0 ) ).toContainText( "Ira" );
			await expect( rows.nth( 2 ) ).toContainText( "Second shared with Ira" );
			await panel.locator( "select" ).selectOption( { label: "Ira" } );
			await expect( rows ).toHaveCount( 2 );
			await panel.locator( "select" ).selectOption( { label: "Everybody" } );
			await expect( rows.nth( 5 ) ).toBeVisible();
			await expect( panel ).not.toContainText( "alone" );
			await owner.keyboard.press( "Escape" );

			// They see nothing of what it was before that. Another test can have left docs that everybody sees.
			const list = await page.evaluate( async () => {
				const list = { page: Page.current , filter: {} , items: [] , next: null , people: new Map() };
				await Past.more( list );
				return list.items.map( ( { what , person = "me" } ) => `${person} ${what}` );
			});
			expect( list.filter( ( one ) => /^Sam (Shared|Second|Before|Theirs)/.test( one ) ) ).toEqual( [ "Sam Shared" , ...Array( 3 ).fill( "Sam Second shared with Ira" ) ] );
			expect( list.join() ).not.toContain( "Before" );

			// Back to where it was shared, with what everybody did since then.
			const back = async ( button ) => {
				await fromMenu( owner , "#bar-history" );
				await rows.nth( 2 ).getByRole( "button" , { name: /^Show how it was/ } ).click();
				await expect( owner.locator( "#past" ) ).toBeVisible();
				const done = owner.evaluate( () => Past.goBack() );
				await expect( owner.locator( "#ask-text" ) ).toContainText( "Others changed something" );
				await owner.locator( `#ask-${button}` ).click();
				await expect( owner.locator( "#ask-text" ) ).not.toContainText( "Others changed something" );
				await owner.locator( "#ask-yes" ).click();
				await done;
				await expect( owner.locator( "#past" ) ).toBeHidden();
			};
			await back( "yes" );
			expect( await read( theirs , "both" ) ).toBe( "Theirs" );
			expect( await read( theirs , "alone" ) ).toBe( "alone" );
			await press( owner );
			expect( await read( theirs , "both" ) ).toBe( "Second" );

			// Only who decides about a doc can delete it for good.
			await run( theirs , () => host.docs.delete( "cards" , "both" ).then( () => "" ) );
			expect( await run( theirs , () => host.docs.purge( "cards" , "both" ) ) ).toBe( "not_allowed" );
			const count = ( page ) => page.evaluate( () => Trash.ofApp( "/test" ).then( ( card ) => [ ...card.querySelectorAll( ".shell-row" ) ].map( ( row ) => row.querySelectorAll( "button" ).length ) ) );
			expect( await count( page ) ).toEqual( [ 1 ] );
			expect( await count( owner ) ).toEqual( [ 2 ] );
		});
	});
}

export async function keyFor( page , host , name , can ) {
	await page.goto( `${host.address}/_host/keys` );
	const body = page.locator( "#manage-body" );
	const button = body.getByRole( "button" , { name: "Make a key" , exact: true } );
	await button.click();
	await body.getByLabel( "Name" , { exact: true } ).fill( name );
	await body.getByLabel( "What it can open" ).selectOption( "ticked" );
	await body.getByLabel( "cards" , { exact: true } ).selectOption( can );
	await button.click();
	const field = body.getByLabel( "Key" , { exact: true } );
	await field.waitFor();
	return field.inputValue();
}

export async function pressStop( page , name ) {
	const row = page.locator( "#manage-body .shell-row" , { hasText: name } );
	await row.getByRole( "button" , { name: "Stop it" , exact: true } ).click();
	await row.getByRole( "button" , { name: "Press again" } ).click();
	await expect( page.locator( "#manage-said" ) ).toContainText( "The key is stopped." );
}
