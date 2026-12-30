// The Security screen, and what follows from what the owner picks there.
import { readFile , writeFile } from "node:fs/promises";
import path from "node:path";
import { expect , test } from "./fixtures.js";
import { answering , make , openApp , read , run , share , together } from "./share.js";

// Each file has a host of its own, because a pick is for all of it.
test.use( { isAlone: "security" } );

const level = ( owner , name ) => owner.locator( "#manage-body .card" ).filter( { has: owner.getByRole( "heading" , { name: "For everything" } ) } ).getByRole( "radio" , { name: new RegExp( `^${name}` ) } );
const changes = ( owner ) => owner.locator( "#manage-body .card" ).filter( { hasText: "What would change" } );
const save = ( owner ) => changes( owner ).getByRole( "button" , { name: "Save" } );

async function openScreen( owner , host ) {
	await owner.goto( `${host.address}/_host/security` );
	await expect( level( owner , "Private" ) ).toBeVisible();
}

// pick chooses a level for everything and saves it. `more` does something else on the screen first.
async function pick( owner , host , name , more = async () => {} ) {
	await openScreen( owner , host );
	await level( owner , name ).check();
	await more();
	// Balanced counts before anything is picked, so there can be nothing to save.
	if ( name === "Balanced" && await changes( owner ).getByText( "Nothing is different" ).isVisible() ) return "";
	await expect( save( owner ) ).toBeEnabled();
	const said = await changes( owner ).innerText();
	await save( owner ).click();
	await expect( owner.getByText( /^Saved\./ ).first() ).toBeVisible();
	return said;
}

// ownFor picks something else for one person.
async function ownFor( owner , name , level ) {
	const own = owner.locator( "#manage-body .card" ).filter( { hasText: "For some only" } );
	const select = own.locator( "select" ).last();
	const value = await select.locator( "option" , { hasText: name } ).getAttribute( "value" );
	await select.selectOption( value );
	await own.getByRole( "radio" , { name: new RegExp( `^${level}` ) } ).last().check();
}

const keepUp = ( page ) => page.evaluate( () => Sharing.keepUp( Page.current ) );
// byLambda has a lambda do something with docs that no page names, and gives the result or the code.
const byLambda = ( frame , verb , input ) => run( frame , ( verb , input ) => host.call( "lambdas/docs" , { requests: [ { verb , input: { collection: "cards" , ...input } } ] } ).then( ( { answers: [ { result , error } ] } ) => error?.code ?? result.data?.title ?? "" ) , verb , input );
const levelIn = async ( host ) => /\nencryption:[^]*?level: "?(\w+)/.exec( await readFile( path.join( host.folder , "config/config.yaml" ) , "utf8" ) )?.[ 1 ];
const wrapOf = ( page ) => page.evaluate( async () => {
	await Owner.open();
	const { wrap } = await Transport.send( "owner.read" , { from: Owner.version.number } );
	return [ Boolean( wrap ) , Owner.version.number ];
});

// This one is first, because it needs a host where nothing was picked before.
test( "a host with an older pick than this browser has seen gets it back" , async ( { owner , host } ) => {
	const reading = () => owner.evaluate( () => Transport.send( "security.read" ) );
	await pick( owner , host , "Convenient" );
	const before = await reading();
	await pick( owner , host , "Private" );
	const now = await reading();
	// show has the host give something else to the screen, and gives what the screen sends when its button is pressed.
	const show = ( given ) => owner.evaluate( async ( given ) => {
		const { send } = Transport;
		const { open } = Shell;
		const sent = [];
		Transport.send = ( verb , input ) => {
			if ( verb === "security.save" ) sent.push( input );
			return verb.startsWith( "security." ) ? Promise.resolve( given ) : send.call( Transport , verb , input );
		};
		Shell.open = () => {};
		try {
			const parts = await Security.show();
			const said = parts.filter( Boolean ).map( ( part ) => part.innerText ).join( " " );
			const button = parts[ 0 ].querySelector?.( "button" );
			if ( said.includes( "older pick" ) && button ) {
				button.click();
				for ( let left = 100; left > 0 && button.disabled; left-- ) await new Promise( ( resolve ) => { setTimeout( resolve , 20 ); } );
			}
			return { said , sent };
		} catch ( error ) {
			return { said: error.code ?? String( error ) , sent };
		} finally {
			Transport.send = send;
			Shell.open = open;
		}
	} , given );
	const older = await show( before );
	expect( older.said ).toContain( "The host has an older pick" );
	// What it lost, exactly as it was. The signature is a new one, which is not the same bytes in
	// every browser, so it is checked as another browser would.
	const { versions } = now.pick;
	expect( older.sent.map( ( { text } ) => text ) ).toEqual( [ versions.at( -1 ).text ] );
	const follow = ( all ) => owner.evaluate( ( all ) => {
		const { key_number: number , sign } = Owner.version.list;
		return Picks.follow( all , { number , sign } ).then( ( found ) => found.length , () => "refused" );
	} , all );
	expect( await follow( [ ...versions.slice( 0 , -1 ) , { ...versions.at( -1 ) , ...older.sent[ 0 ] } ] ) ).toBe( versions.length );
	expect( await follow( [ ...versions.slice( 0 , -1 ) , { ...versions.at( -1 ) , signature: versions[ 0 ].signature } ] ) ).toBe( "refused" );
	const none = await show( { ...before , pick: null } );
	expect( none.sent.map( ( { text } ) => text ) ).toEqual( versions.map( ( { text } ) => text ) );
	// One that somebody else signed counts no more than none.
	const signed = { ...versions.at( -1 ) , signature: versions.at( -1 ).signature.replace( /^./ , ( sign ) => sign === "A" ? "B" : "A" ) };
	expect( await show( { ...now , pick: { ...now.pick , versions: [ ...versions.slice( 0 , -1 ) , signed ] } } ) ).toEqual( { said: "not_signed" , sent: [] } );
	// The next one begins with what counts before anything is picked.
	await pick( owner , host , "Balanced" );
});

test( "the host opens what the owner lets it, and nothing after that" , async ( { owner , browser , host } ) => {
	test.slow();
	await together( { owner , browser , host } , "Alex" , async ( { page , mine , theirs , other } ) => {
		for ( const id of [ "own" , "both" ] ) expect( await make( mine , id ) ).toBe( "" );
		expect( await make( theirs , "theirs" ) ).toBe( "" );
		await answering( owner , "yes" , () => share( mine , "both" , [ { account: other , can: "change" } ] ) );
		expect( await byLambda( mine , "docs.get" , { id: "own" } ) ).toBe( "no_key" );

		const said = await pick( owner , host , "Convenient" );
		expect( said ).toContain( "The host can open everything of" );
		expect( said ).toContain( "cards: 3 end-to-end docs can be opened by the host." );
		expect( await levelIn( host ) ).toBe( "convenient" );
		let [ now , then ] = [ await openApp( owner , host ) , await openApp( page , host ) ];
		await keepUp( owner );
		await keepUp( page );
		for ( const [ frame , id ] of [ [ now , "own" ] , [ now , "both" ] , [ then , "both" ] , [ then , "theirs" ] ] ) expect( await byLambda( frame , "docs.get" , { id } ) , id ).toBe( id );
		// Nobody gets to more by it than they have.
		expect( await byLambda( then , "docs.get" , { id: "own" } ) ).toBe( "not_found" );
		expect( await byLambda( now , "docs.set" , { id: "both" , fields: { title: "by it" } } ) ).toBe( "" );
		expect( await byLambda( now , "docs.create" , { id: "new" , data: { title: "made" } } ) ).toBe( "" );
		for ( const frame of [ now , then ] ) expect( await read( frame , "both" ) ).toBe( "by it" );
		expect( await read( now , "new" ) ).toBe( "made" );
		// A call that names docs needs no keys of the browser, so its job can outlast the host.
		expect( await owner.evaluate( () => Picks.opens( Page.current , [ { collection: Docs.collection( Page.current , { collection: "cards" } ) , ids: new Set( [ "own" , "both" , "new" ] ) } ] ) ) ).toBe( true );

		// Whoever is an exception takes along what is shared with them.
		const less = await pick( owner , host , "Convenient" , () => ownFor( owner , "Alex" , "Private" ) );
		expect( less ).toContain( "The host can open nothing of Alex." );
		expect( less ).toContain( "Nobody can bring back Alex" );
		expect( less ).toContain( "cards: 2 docs cannot be opened by the host any more." );
		[ now , then ] = [ await openApp( owner , host ) , await openApp( page , host ) ];
		expect( await byLambda( now , "docs.get" , { id: "own" } ) ).toBe( "own" );
		expect( await byLambda( now , "docs.get" , { id: "both" } ) ).toBe( "no_key" );
		expect( await byLambda( then , "docs.get" , { id: "theirs" } ) ).toBe( "no_key" );
		await keepUp( owner );
		await keepUp( page );
		for ( const frame of [ now , then ] ) expect( await read( frame , "both" ) ).toBe( "by it" );
		expect( await byLambda( now , "docs.get" , { id: "both" } ) ).toBe( "no_key" );
		// The browser says so before it shares one with such a person.
		await owner.evaluate( () => {
			const { show } = Ask;
			window.asked = [];
			Ask.show = ( heading ) => { window.asked.push( heading ); return Promise.resolve( true ); };
			window.askAgain = () => { Ask.show = show; };
		});
		expect( await share( now , "own" , [ { account: other , can: "read" } ] ) ).toEqual( [ "Alex read" , "Sam change" ] );
		expect( await owner.evaluate( () => { window.askAgain(); return window.asked; } ) ).toContain( "The host can open this until now" );
		expect( await read( then , "own" ) ).toBe( "own" );
		expect( await byLambda( now , "docs.get" , { id: "own" } ) ).toBe( "no_key" );
		expect( await byLambda( now , "docs.get" , { id: "new" } ) ).toBe( "made" );

		// Back to nothing. What is there still opens for the people.
		await pick( owner , host , "Private" );
		[ now , then ] = [ await openApp( owner , host ) , await openApp( page , host ) ];
		expect( await byLambda( now , "docs.get" , { id: "new" } ) ).toBe( "no_key" );
		await keepUp( owner );
		await keepUp( page );
		for ( const [ id , title ] of [ [ "own" , "own" ] , [ "both" , "by it" ] , [ "new" , "made" ] ] ) expect( await read( now , id ) ).toBe( title );
		expect( await run( now , () => host.docs.set( "cards" , "new" , { title: "after" } ).then( () => "" ) ) ).toBe( "" );
		now = await openApp( owner , host );
		expect( await read( now , "new" ) ).toBe( "after" );
		expect( await byLambda( now , "docs.get" , { id: "new" } ) ).toBe( "no_key" );
	});
});

test( "people are told what is so, and the owner cannot open what they may not" , async ( { owner , browser , host } ) => {
	await pick( owner , host , "Balanced" );
	await together( { owner , browser , host } , "Kim" , async ( { page } ) => {
		const told = async () => {
			await page.goto( `${host.address}/_host/account` );
			await expect( page.locator( "#account-devices" ) ).toBeVisible();
			return await page.locator( "#account-opens" ).isVisible() ? page.locator( "#account-opens-text" ).innerText() : "";
		};
		expect( await told() ).toContain( "the owner of this host" );
		expect( ( await wrapOf( page ) )[ 0 ] ).toBe( true );
		// A new recovery key says who can help without it.
		const warned = async () => {
			await page.locator( "#account-recovery-button" ).click();
			await expect( page.locator( "#recovery-saved" ) ).toBeVisible();
			return page.locator( "#recovery-warning" ).innerText();
		};
		expect( await warned() ).toContain( "only the owner of this host can bring you back" );
		await pick( owner , host , "Private" );
		await told();
		expect( await warned() ).toContain( "nobody can open your docs again" );
		expect( await told() ).toBe( "Only you and the people you share them with. The host cannot." );
		const [ hasWrap , number ] = await wrapOf( page );
		expect( hasWrap ).toBe( false );
		// Their browser leaves it at that.
		await told();
		expect( await wrapOf( page ) ).toEqual( [ false , number ] );
		await pick( owner , host , "Balanced" );
		await told();
		expect( ( await wrapOf( page ) )[ 0 ] ).toBe( true );
		await openScreen( owner , host );
		await owner.locator( "#manage-body summary" ).first().click();
		await owner.getByLabel( "What My account says" ).first().selectOption( "hidden" );
		await save( owner ).click();
		await expect( owner.getByText( /^Saved\./ ).first() ).toBeVisible();
		expect( await told() ).toBe( "" );
		const frame = await openApp( page , host );
		expect( await make( frame , "quiet" ) ).toBe( "" );
		expect( await run( frame , () => host.docs.get( "cards" , "quiet" ).then( ( { mode } ) => mode ?? "" ) ) ).toBe( "" );
	});
	// The owner has nobody to be told about.
	await owner.goto( `${host.address}/_host/account` );
	await expect( owner.locator( "#account-devices" ) ).toBeVisible();
	await expect( owner.locator( "#account-opens" ) ).toBeHidden();
});

test( "a level that somebody wrote in the file waits for the owner" , async ( { owner , host } ) => {
	const file = path.join( host.folder , "config/config.yaml" );
	const write = async ( name ) => {
		const text = await readFile( file , "utf8" );
		await writeFile( file , text.replace( /(\nencryption:[^]*?level: "?)\w+/ , `$1${name}` ) );
	};
	await pick( owner , host , "Private" );
	const asked = owner.locator( "#manage-body .card" ).filter( { hasText: "The config.yaml says something else" } );
	for ( const [ button , wanted ] of [ [ "Keep mine" , "Private" ] , [ "Use that" , "Convenient" ] ] ) {
		await write( "convenient" );
		await owner.goto( `${host.address}/_host/attention` );
		const entry = owner.locator( "#manage-body > *" , { hasText: "The config.yaml of the host asks for another level of security" } ).last();
		await entry.getByRole( "button" , { name: "Open" } ).first().click();
		await expect( asked ).toContainText( "It says Convenient." );
		await expect( level( owner , "Private" ) ).toBeChecked();
		await asked.getByRole( "button" , { name: button } ).click();
		await expect( asked ).toBeHidden();
		await expect( level( owner , wanted ) ).toBeChecked();
		expect( await levelIn( host ) ).toBe( wanted.toLowerCase() );
	}
});
