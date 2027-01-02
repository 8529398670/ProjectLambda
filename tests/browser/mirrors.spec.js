// Mirrors of docs that the host cannot read: a browser of each side takes its turns.
import { expect , isOpen , test } from "./fixtures.js";
import { openApp , send } from "./copying.js";
import { body } from "./exporting.js";
import { second , set } from "./moving.js";
import { allow , answering , make , read , run , settle , together } from "./share.js";

test.use( { isAlone: "mirrors" } );
test.setTimeout( 90_000 );

const mirrors = async ( page ) => ( await send( page , "mirrors.list" ) ).items;
const titles = ( frame ) => run( frame , () => host.docs.list( "cards" ).then( ( docs ) => docs.map( ( { data } ) => data.title ).sort() ) );
const idOf = ( frame , title ) => run( frame , ( title ) => host.docs.list( "cards" ).then( ( docs ) => docs.find( ( { data } ) => data.title === title )?.id ?? "" ) , title );

// know has each browser say who the other one is, as its person does when they are asked.
const know = ( page , from , to ) => page.evaluate( async ( [ from , to ] ) => {
	const { me , ask } = await Sharing.open( await Page.openAccount( from ) );
	const one = ( await Trust.of( me , ask , [ to ] ) ).get( to );
	if ( one.state === "new" ) Trust.accept( one );
} , [ from , to ] );

// begin offers a mirror in one browser and says yes in the other.
const begin = async ( [ one , from ] , [ other , to ] , what , both ) => {
	// The owner lets somebody have mirrors. In these tests that is the other side.
	expect( await send( other , "copies.switch" , { account: from , is_on: true } ) ).toBe( "" );
	await know( one , from , to );
	await know( other , to , from );
	await one.evaluate( async ( [ from , to , what , both ] ) => {
		const { items } = await Transport.send( "mirrors.people" , { from } );
		await Mirrors.offer( from , items.find( ( { id } ) => id === to ) , what , "" , both );
	} , [ from , to , what , both ] );
	await other.evaluate( async () => {
		const [ one ] = ( await Transport.send( "mirrors.list" ) ).items;
		await Mirrors.accept( one , one.to );
	});
};

// until has the browsers take turns until a check is right.
const until = ( pages , look ) => expect.poll( async () => {
	for ( const page of pages ) await page.evaluate( () => Mirrors.keepUp() );
	return look();
} , { timeout: 30_000 } );

test( "a one-way mirror keeps a copy in step" , async ( { owner , browser , host } ) => {
	await together( { owner , browser , host } , "Mira" , async ( { page , mine , theirs , sam , other } ) => {
		const pages = [ page , owner ];
		const file = await run( theirs , async () => {
			const board = await host.docs.create( "cards" , { title: "Board" , lines: [] } );
			const card = await host.docs.create( "cards" , { title: "Card" , lines: [ board.id ] } );
			const file = await host.files.put( "cards" , card.id , new File( [ "what is in it" ] , "note.txt" , { type: "text/plain" } ) );
			await host.docs.set( "cards" , card.id , { picture: file.id } );
			return file.id;
		});
		await begin( [ page , other ] , [ owner , sam ] , { kind: "all" } , false );
		await until( pages , () => titles( mine ) ).toEqual( [ "Board" , "Card" ] );
		const [ board , card ] = [ await idOf( mine , "Board" ) , await idOf( mine , "Card" ) ];
		const look = () => run( mine , ( id ) => host.docs.get( "cards" , id ).then( ( { data , is_mirrored } ) => [ data.lines , Boolean( data.picture ) , is_mirrored ] ) , card );
		await until( pages , look ).toEqual( [ [ board ] , true , true ] );
		const picture = await run( mine , ( id ) => host.docs.get( "cards" , id ).then( ( { data } ) => data.picture ) , card );
		expect( picture ).not.toBe( file );
		expect( await run( mine , ( id ) => host.files.get( id ).then( ( { blob } ) => blob.text() ) , picture ) ).toBe( "what is in it" );

		// It follows, and whoever has the copy cannot change it.
		const from = await idOf( theirs , "Card" );
		expect( await set( theirs , from , "Later" ) ).toBe( "" );
		await until( pages , () => read( mine , card ) ).toBe( "Later" );
		expect( await set( mine , card , "No" ) ).toBe( "mirrored" );
		expect( await run( mine , ( id ) => host.files.delete( id ) , picture ) ).toBe( "mirrored" );
		expect( await run( mine , () => host.send( "docs.batch" , { changes: [] , mirror: {} } ) ) ).toBe( "bad_input" );
		await run( theirs , ( id ) => host.files.delete( id ) , file );
		await until( pages , () => run( mine , ( id ) => host.files.list( "cards" , id ).then( ( files ) => files.length ) , card ) ).toBe( 0 );
		await run( theirs , ( id ) => host.docs.delete( "cards" , id ) , from );
		await until( pages , () => read( mine , card ) ).toBe( "not_found" );
		await run( theirs , ( id ) => host.docs.restore( "cards" , id ) , from );
		await until( pages , () => read( mine , card ) ).toBe( "Later" );
		await until( pages , async () => ( await mirrors( page ) ).map( ( one ) => [ one.state , one.waits_for_from + one.waits_for_to + one.waits_for_host ] ) ).toEqual( [ [ "going" , 0 ] ] );

		// The history says whose change it was.
		const through = await owner.evaluate( async () => ( await Docs.ask( Page.current , "actions.list" , {} ) ).items.map( ( one ) => one.through ).filter( Boolean ) );
		expect( new Set( through ) ).toEqual( new Set( [ "Mira" ] ) );

		// Ending it leaves ordinary docs, or puts the copies into the trash.
		await owner.goto( `${host.address}/_host/account` );
		await owner.locator( "a[href='/_host/mirrors']" ).click();
		await body( owner ).getByRole( "button" , { name: "End it and delete my copies" } ).click();
		await owner.locator( "#ask-yes" ).click();
		await expect( owner.locator( "#manage-said" ) ).toHaveText( /ended/ );
		expect( await mirrors( page ) ).toEqual( [] );
		const again = await openApp( owner , host , sam );
		expect( await titles( again ) ).toEqual( [] );
		expect( await titles( theirs ) ).toEqual( [ "Board" , "Later" ] );
	});
});

test( "a two-way mirror has what both did" , async ( { owner , browser , host } ) => {
	await together( { owner , browser , host } , "Tove" , async ( { page , mine , theirs , sam , other } ) => {
		const pages = [ page , owner ];
		await make( theirs , "theirs" );
		await make( mine , "mine" );
		await begin( [ page , other ] , [ owner , sam ] , { kind: "all" } , true );
		for ( const frame of [ mine , theirs ] ) await until( pages , () => titles( frame ) ).toEqual( [ "mine" , "theirs" ] );
		const copy = await idOf( mine , "theirs" );
		const change = ( frame , id , fields ) => run( frame , ( id , fields ) => host.docs.set( "cards" , id , fields ).then( () => "" ) , id , fields );

		// Different fields both stay. Of the same one the later counts, and the other one is in the history.
		expect( await change( theirs , "theirs" , { title: "Early" , one: 1 } ) ).toBe( "" );
		await page.waitForTimeout( 1100 );
		expect( await change( mine , copy , { title: "Late" , two: 2 } ) ).toBe( "" );
		const dataOf = ( frame , id ) => run( frame , ( id ) => host.docs.get( "cards" , id ).then( ( { data } ) => [ data.title , data.one , data.two ] ) , id );
		await until( pages , () => dataOf( theirs , "theirs" ) ).toEqual( [ "Late" , 1 , 2 ] );
		await until( pages , () => dataOf( mine , copy ) ).toEqual( [ "Late" , 1 , 2 ] );
		const had = ( frame , id ) => run( frame , ( id ) => host.docs.copies( "cards" , id ).then( ( { items } ) => items.map( ( { data } ) => data.title ) ) , id );
		expect( await had( theirs , "theirs" ) ).toContain( "Early" );
		expect( await had( mine , copy ) ).toContain( "Early" );

		// A file of the copy goes back, and so does its end.
		await mine.evaluate( ( id ) => host.files.put( "cards" , id , new File( [ "back" ] , "back.txt" , { type: "text/plain" } ) ) , copy );
		const texts = () => run( theirs , async () => Promise.all( ( await host.files.list( "cards" , "theirs" ) ).map( async ( { id } ) => ( await host.files.get( id ) ).blob.text() ) ) );
		await until( pages , texts ).toEqual( [ "back" ] );
		await run( mine , ( id ) => host.docs.delete( "cards" , id ) , copy );
		await until( pages , () => read( theirs , "theirs" ) ).toBe( "not_found" );
		await run( theirs , () => host.docs.restore( "cards" , "theirs" ) );
		await until( pages , () => read( mine , copy ) ).toBe( "Late" );
		for ( const { id } of await mirrors( page ) ) await send( page , "mirrors.end" , { id } );
		expect( await set( mine , copy , "Apart" ) ).toBe( "" );
	});
});

test( "only one side is for the host to read" , async ( { owner , host } ) => {
	await settle( owner , "cards" , "new_docs: {encryption: end-to-end}" );
	await owner.goto( `${host.address}/test` );
	await isOpen( owner );
	const there = await second( owner , "Open side" );
	const [ from , to ] = await owner.evaluate( async ( there ) => {
		const { items } = await Transport.send( "collections.all" );
		const { id , text } = items.find( ( one ) => one.instance.id === there && one.name === "cards" );
		await Transport.send( "collections.save" , { id , instance: there , base: text , text: "name: cards\nnew_docs: {encryption: host-readable}\n" } );
		await InstanceList.makeAccount( there , "Sam" , "owner" );
		const { items: accounts } = await Transport.send( "accounts.list" );
		return [ Page.current.me.id , accounts.find( ( { instance } ) => instance.id === there ).id ];
	} , there );
	const here = await openApp( owner , host , from );
	expect( await make( here , "sealed" ) ).toBe( "" );
	// Both accounts are the owner's, so nobody else is asked. But the docs go where the host reads them.
	const offer = () => owner.evaluate( async ( [ from , to ] ) => {
		const { items } = await Transport.send( "mirrors.people" , { from } );
		return Mirrors.offer( from , items.find( ( { id } ) => id === to ) , { kind: "all" } , "" , true ).then( String , ( { code , message } ) => code ?? message );
	} , [ from , to ] );
	expect( await answering( owner , "no" , offer ) ).toBe( "not_allowed" );
	expect( await mirrors( owner ) ).toEqual( [] );
	expect( await answering( owner , "yes" , offer ) ).toBe( "true" );
	const inStep = () => until( [ owner ] , async () => ( await mirrors( owner ) ).map( ( one ) => one.in_step !== null && one.waits_for_from + one.waits_for_to + one.waits_for_host === 0 ) ).toEqual( [ true ] );
	await inStep();
	const far = await openApp( owner , host , to );
	expect( await titles( far ) ).toEqual( [ "sealed" ] );
	expect( await run( far , () => host.docs.list( "cards" ).then( ( [ { mode } ] ) => mode ) ) ).toBe( "host-readable" );
	await answering( owner , "yes" , () => set( far , "sealed" , "From afar" ) );
	const near = await openApp( owner , host , from );
	await until( [ owner ] , () => read( near , "sealed" ) ).toBe( "From afar" );
	expect( await run( near , () => host.docs.get( "cards" , "sealed" ).then( ( { mode } ) => mode ) ) ).toBe( "end-to-end" );
	for ( const { id } of await mirrors( owner ) ) await send( owner , "mirrors.end" , { id } );
});

test( "a mirror of one doc begins where somebody would copy it" , async ( { owner , browser , host } ) => {
	await together( { owner , browser , host } , "Odd" , async ( { mine , theirs , other } ) => {
		expect( await send( owner , "copies.switch" , { account: other , is_on: true } ) ).toBe( "" );
		for ( const id of [ "only" , "not" ] ) expect( await make( mine , id ) ).toBe( "" );
		await mine.evaluate( () => { host.send( "page.copies" , { collection: "cards" , id: "only" } ); } );
		await body( owner ).getByRole( "button" , { name: "Keep it the same in both places instead" } ).click();
		await body( owner ).getByLabel( "With whom" ).selectOption( other );
		await owner.addLocatorHandler( owner.locator( "#ask-yes" ) , ( yes ) => yes.click() );
		await body( owner ).getByRole( "button" , { name: "Offer it" } ).click();
		await expect( body( owner ) ).toContainText( "Only one doc: only" );
		expect( await titles( theirs ) ).toEqual( [] );
		const [ one ] = await mirrors( owner );
		expect( [ one.state , one.covers.map( ( { goes } ) => goes ) ] ).toEqual( [ "offered" , [ 1 ] ] );
		await send( owner , "mirrors.end" , { id: one.id } );
	});
});

test( "a browser takes no turn that the host made up" , async ( { owner , browser , host } ) => {
	await together( { owner , browser , host } , "Vera" , async ( { page , theirs , sam , other } ) => {
		await make( theirs , "secret" );
		// Neither browser takes a turn by itself, or nothing would be left to look at.
		for ( const one of [ page , owner ] ) await one.evaluate( () => { Mirrors.keepUp = async () => {}; } );
		await begin( [ page , other ] , [ owner , sam ] , { kind: "collection" , collection: await page.evaluate( () => Page.current.collections.find( ( { name } ) => name === "cards" ).id ) } , false );
		let due;
		await expect.poll( async () => { due = ( await send( page , "mirrors.due" ) ).items; return due.length; } , { timeout: 15_000 } ).toBe( 1 );
		const tries = await page.evaluate( async ( [ one ] ) => {
			const goes = async ( change ) => {
				const other = structuredClone( one );
				change( other , other.docs[ 0 ] );
				try {
					const context = await Mirrors.open( other );
					return await Mirrors.turn( context , other.docs[ 0 ] );
				} catch ( error ) { return error.constructor.name; }
			};
			const agreed = ( change ) => ( one ) => {
				const text = JSON.parse( one.text );
				change( text );
				one.text = JSON.stringify( text );
			};
			return [
				// Everything, where the person said one collection.
				await goes( agreed( ( text ) => { text.what = JSON.stringify( { kind: "all" } ); } ) ),
				await goes( agreed( ( text ) => { text.to_opens = [ "cards" ]; } ) ),
				await goes( ( one ) => { one.two_way = true; } ),
				// As if the host read the docs there.
				await goes( ( _ , doc ) => { doc.other_is_sealed = false; } ),
				await goes( ( _ , doc ) => { doc.doc = Transport.newId(); } ),
				await goes( () => {} ),
			];
		} , due );
		expect( tries ).toEqual( [ "CannotOpen" , "CannotOpen" , "CannotOpen" , "CannotOpen" , "CannotOpen" , true ] );
		for ( const { id } of await mirrors( page ) ) await send( page , "mirrors.end" , { id } );
	});
});

for ( const isReadable of [ false , true ] ) test( `a group goes to another instance with its files, ${isReadable ? "for" : "not for"} the host to read` , async ( { owner , host } ) => {
	await settle( owner , "cards" , `new_docs: {encryption: ${isReadable ? "host-readable" : "end-to-end"}}` );
	await owner.goto( `${host.address}/test` );
	await isOpen( owner );
	if ( isReadable ) await allow( owner );
	const there = await second( owner , `Crew ${isReadable}` );
	const [ from , to ] = await owner.evaluate( async ( there ) => {
		await InstanceList.makeAccount( there , "Sam" , "owner" );
		const { items } = await Transport.send( "accounts.list" );
		return [ Page.current.me.id , items.find( ( { instance } ) => instance.id === there ).id ];
	} , there );
	const here = await openApp( owner , host , from );
	const name = ( id ) => `${id}-${isReadable}`;
	// Whether there is a question depends on where the host can read the docs.
	await owner.addLocatorHandler( owner.locator( "#ask-yes" ) , ( yes ) => yes.click() );
	const group = await run( here , ( name ) => host.groups.create( name , [] ).then( ( { id } ) => id ) , name( "Crew" ) );
	expect( await make( here , name( "plan" ) , { group } ) ).toBe( "" );
	expect( await make( here , name( "private" ) ) ).toBe( "" );
	await here.evaluate( ( id ) => host.files.put( "cards" , id , new File( [ "the plan" ] , "plan.txt" , { type: "text/plain" } ) ) , name( "plan" ) );

	// Both accounts are the owner's, so nobody else has to say yes.
	await owner.goto( `${host.address}/_host/mirrors` );
	const form = body( owner );
	await form.getByLabel( "From" , { exact: true } ).selectOption( from );
	await form.getByLabel( "What it is of" ).selectOption( { label: await form.getByLabel( "What it is of" ).locator( "option" , { hasText: name( "Crew" ) } ).textContent() } );
	await form.getByLabel( "With whom" ).selectOption( to );
	await form.getByLabel( "Which way" ).selectOption( "two" );
	await form.getByRole( "button" , { name: "Offer it" } ).click();
	await expect( owner.locator( "#manage-said" ) ).toHaveText( /begins/ );
	await until( [ owner ] , async () => ( await mirrors( owner ) ).map( ( one ) => one.in_step !== null && one.waits_for_from + one.waits_for_to + one.waits_for_host === 0 ) ).toEqual( [ true ] );

	const far = await openApp( owner , host , to );
	expect( await titles( far ) ).toEqual( [ name( "plan" ) ] );
	expect( await run( far , ( id ) => host.files.list( "cards" , id ).then( async ( [ { id } ] ) => ( await host.files.get( id ) ).blob.text() ) , name( "plan" ) ) ).toBe( "the plan" );
	// Somebody can be put into the group there, as into any other.
	expect( await run( far , () => host.groups.list().then( ( { items = [] , ...rest } ) => ( items.length ? items : Object.values( rest ) ).flat().filter( ( one ) => !one.is_everyone ).map( ( { name } ) => name ) ) ) ).toEqual( [ name( "Crew" ) ] );
	await owner.removeLocatorHandler( owner.locator( "#ask-yes" ) );
	const change = () => set( far , name( "plan" ) , "From there" );
	expect( await ( isReadable ? answering( owner , "yes" , change ) : change() ) ).toBe( "" );
	const near = await openApp( owner , host , from );
	await until( [ owner ] , () => read( near , name( "plan" ) ) ).toBe( "From there" );
	for ( const { id } of await mirrors( owner ) ) await send( owner , "mirrors.end" , { id } );
});
