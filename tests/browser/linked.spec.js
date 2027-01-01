// Two instances that are linked: what the owner sets, and the one view that a page has of both.
import { expect , frameOf , test } from "./fixtures.js";
import { second } from "./moving.js";
import { comeBack , goAway , isSent } from "./waiting.js";
import { listed , make , read , run , settle , together } from "./share.js";

test.use( { isAlone: "linked" } );
test.setTimeout( 120_000 );

const ALL = { sees: true , shares: true , opens: true , counts: true };

const link = ( owner , from , to , ticks = {} ) => owner.evaluate( async ( [ from , to , ticks ] ) => {
	await Transport.send( "links_between.save" , { from: { instance: from } , to: { instance: to } , sees: false , shares: false , opens: false , counts: false , role: "user" , ...ticks } );
	await Linked.keepUp();
	const { items } = await Transport.send( "links_between.list" );
	return items[ 0 ].id;
} , [ from , to , ticks ] );

const unlink = ( owner , id ) => owner.evaluate( ( id ) => Transport.send( "links_between.end" , { id } ).then( () => "" ) , id );

const sidesOf = ( page ) => page.evaluate( () => Page.current.sides.map( ( { instance } ) => instance.short_name ) );

const open = async ( page , host , account ) => {
	await page.goto( `${host.address}/` );
	await page.waitForFunction( () => typeof Switch === "object" );
	await page.evaluate( ( account ) => { Switch.open( account , "/test" ); } , account );
	await page.waitForFunction( ( account ) => Page.current?.me.id === account , account );
	return frameOf( page );
};

// begin gives an account of the owner in a second instance, whose docs the host can read or not as well.
const begin = async ( owner , name , isReadable ) => {
	const there = await second( owner , name );
	const [ here , sam ] = await owner.evaluate( async ( there ) => [ Page.current.instance.id , await InstanceList.makeAccount( there , "Sam" , "owner" ) ] , there );
	await owner.evaluate( async ( [ there , isReadable ] ) => {
		const { items } = await Transport.send( "collections.all" );
		const { id , text } = items.find( ( one ) => one.instance.id === there && one.name === "cards" );
		await Transport.send( "collections.save" , { id , instance: there , base: text , text: `name: cards\nfilter: [title, size]\nnew_docs: {encryption: ${isReadable ? "host-readable" : "end-to-end"}}\n` } );
	} , [ there , isReadable ] );
	return { there , here , sam };
};

// agree has somebody say yes to all that they are asked.
const agree = ( page ) => page.evaluate( () => { Ask.show = () => Promise.resolve( true ); } );

const allowSides = ( page ) => page.evaluate( async () => {
	for ( const side of Sides.all( Page.current ) ) await Docs.allow( side , Docs.collection( side , { collection: "cards" } ) );
});

for ( const isReadable of [ false , true ] ) test( `a page has one view of two instances with ${isReadable ? "host-readable" : "end-to-end"} docs` , async ( { owner , browser , host } ) => {
	await together( { owner , browser , host , isReadable } , "Nora" , async ( { page , theirs , sam , other } ) => {
		const { there , here , sam: samThere } = await begin( owner , `Side ${isReadable}` , isReadable );
		await agree( owner );
		await agree( page );
		const id = await link( owner , here , there , ALL );
		const short = await owner.evaluate( async ( there ) => ( await Transport.send( "instances.all" ) ).items.find( ( { id } ) => id === there ).short_name , there );

		// A page that was open before reaches the other instance by itself.
		await expect.poll( () => sidesOf( page ) , { timeout: 20_000 } ).toEqual( [ short ] );
		const guest = await page.evaluate( () => Page.current.sides[ 0 ].me.id );
		if ( isReadable ) await allowSides( page );

		// The owner has a place in both, and shares a group there with the guest.
		const sams = await open( owner , host , samThere );
		await agree( owner );
		if ( isReadable ) await allowSides( owner );
		const group = await run( sams , ( guest ) => host.groups.create( "Board" , [ { account: guest , can: "change" } ] ).then( ( { id } ) => id ) , guest );
		const fill = ( frame , docs , options = {} ) => run( frame , ( docs , options ) => docs.reduce( ( before , [ id , size ] ) => before.then( () => host.docs.create( "cards" , { title: id , size } , { id , ...options } ) ) , Promise.resolve() ).then( () => "" ) , docs , options );
		expect( await fill( sams , [ [ "there-a" , 5 ] , [ "there-b" , 1 ] , [ "both" , 100 ] ] , { group } ) ).toBe( "" );
		expect( await fill( sams , [ [ "secret" , 7 ] ] ) ).toBe( "" );
		expect( await fill( theirs , [ [ "here-a" , 4 ] , [ "here-b" , 2 ] , [ "here-c" , 6 ] , [ "both" , 3 ] ] ) ).toBe( "" );

		await expect.poll( () => listed( theirs ) ).toEqual( [ "both" , "here-a" , "here-b" , "here-c" , "there-a" , "there-b" ] );
		// Both of the docs with one ID come only if the page asks for every instance.
		const every = await run( theirs , () => host.docs.list( "cards" , { instance: "*" } ).then( ( docs ) => docs.filter( ( { id } ) => id === "both" ).map( ( { data } ) => data.size ).sort() ) );
		expect( every ).toEqual( [ 100 , 3 ] );
		const where = ( id , more = {} ) => run( theirs , ( id , more ) => host.docs.get( "cards" , id , more ).then( ( { data , instance } ) => [ data.size , instance ] ) , id , more );
		expect( await where( "there-a" ) ).toEqual( [ 5 , short ] );
		expect( await where( "here-a" ) ).toEqual( [ 4 , "home" ] );
		expect( await where( "secret" ) ).toBe( "not_found" );
		// The same ID on both is that of their own side, unless the page names the other one.
		expect( await where( "both" ) ).toEqual( [ 3 , "home" ] );
		expect( await where( "both" , { instance: short } ) ).toEqual( [ 100 , short ] );
		expect( await where( "both" , { instance: "nowhere" } ) ).toBe( "no_instance" );

		// Queries are as if all docs were in one instance, page by page.
		const query = ( sort , limit ) => run( theirs , async ( sort , limit ) => {
			const found = [];
			let cursor;
			do {
				const part = await host.docs.query( "cards" , { where: { field: "size" , op: "under" , value: 50 } , sort , limit , cursor , fields: [ "title" ] } );
				found.push( ...part.items.map( ( { data } ) => JSON.stringify( data ) ) );
				cursor = part.next;
			} while ( cursor );
			return found.map( ( text ) => JSON.parse( text ).title );
		} , sort , limit );
		const upward = [ "there-b" , "here-b" , "both" , "here-a" , "there-a" , "here-c" ];
		for ( const limit of [ 1 , 2 , 3 , 50 ] ) {
			expect( await query( [ { field: "size" } ] , limit ) ).toEqual( upward );
			expect( await query( [ { field: "size" , descending: true } ] , limit ) ).toEqual( upward.toReversed() );
		}
		const totals = await run( theirs , () => host.docs.query( "cards" , { where: { field: "size" , op: "under" , value: 50 } , count: true , totals: { values: [ { field: "size" , give: [ "average" , "smallest" , "largest" ] } ] } } ).then( ( { count , totals } ) => [ count , totals ] ) );
		expect( totals ).toEqual( [ 6 , [ { group: [] , count: 6 , values: [ { field: "size" , count: 6 , left_out: 0 , average: 3.5 , smallest: 1 , largest: 6 } ] } ] ] );

		// A change goes where the doc is, and a new doc to the instance of its group.
		const set = ( id , title ) => run( theirs , ( id , title ) => host.docs.set( "cards" , id , { title } ).then( () => "" ) , id , title );
		expect( await set( "there-a" , "Changed" ) ).toBe( "" );
		await expect.poll( () => read( sams , "there-a" ) ).toBe( "Changed" );
		expect( await make( theirs , "new" , { group } ) ).toBe( "" );
		await expect.poll( () => read( sams , "new" ) ).toBe( "new" );
		const batch = ( ...ids ) => run( theirs , ( ids ) => host.docs.batch( ids.map( ( id ) => ( { verb: "docs.set" , input: { collection: "cards" , id , fields: { done: true } } } ) ) ).then( () => "" ) , ids );
		expect( await batch( "there-b" , "here-b" ) ).toBe( "two_instances" );
		expect( await batch( "there-b" , "new" ) ).toBe( "" );

		// Files and groups are found where they are.
		const text = await theirs.evaluate( async () => {
			await host.files.put( "cards" , "there-b" , new File( [ "beside" ] , "a.txt" , { type: "text/plain" } ) );
			return ( await host.files.get( ( await host.files.list( "cards" , "there-b" ) )[ 0 ].id ) ).blob.text();
		});
		expect( text ).toBe( "beside" );
		expect( await run( theirs , ( id ) => host.groups.members( id ).then( ( members ) => members.length ) , group ) ).toBe( 2 );

		// What the other one changes shows by itself.
		await theirs.evaluate( () => { window.seen = []; host.docs.watch( "cards" , "there-b" , ( doc ) => window.seen.push( doc?.data.title ?? null ) ); } );
		await expect.poll( () => theirs.evaluate( () => window.seen.at( -1 ) ) ).toBe( "there-b" );
		await run( sams , () => host.docs.set( "cards" , "there-b" , { title: "Live" } ) );
		await expect.poll( () => theirs.evaluate( () => window.seen.at( -1 ) ) ).toBe( "Live" );

		// Undo takes the newest of both, and redo brings them back in the order they were made.
		await page.evaluate( () => { Page.current.hears = true; } );
		expect( await set( "here-a" , "First" ) ).toBe( "" );
		expect( await set( "there-a" , "Second" ) ).toBe( "" );
		const titles = async () => [ await read( theirs , "here-a" ) , await read( theirs , "there-a" ) ];
		const press = ( direction ) => page.evaluate( ( direction ) => Undo.press( direction ) , direction );
		expect( await press( "undo" ) ).toBe( true );
		expect( await titles() ).toEqual( [ "First" , "Changed" ] );
		expect( await press( "undo" ) ).toBe( true );
		expect( await titles() ).toEqual( [ "here-a" , "Changed" ] );
		expect( await press( "redo" ) ).toBe( true );
		expect( await titles() ).toEqual( [ "First" , "Changed" ] );
		expect( await press( "redo" ) ).toBe( true );
		expect( await titles() ).toEqual( [ "First" , "Second" ] );

		// A tick that is taken away counts at once, also for a page that is open.
		await link( owner , here , there , { ...ALL , shares: false , counts: false } );
		await expect.poll( () => listed( theirs ) , { timeout: 20_000 } ).toEqual( [ "both" , "here-a" , "here-b" , "here-c" ] );
		await expect.poll( () => theirs.evaluate( () => window.seen.at( -1 ) ) , { timeout: 20_000 } ).toBeNull();
		await link( owner , here , there , ALL );
		// The group has a newer secret, which the browser of whoever manages it gives.
		await expect.poll( async () => {
			await owner.evaluate( () => Sharing.keepUp( Page.current ) );
			return ( await listed( theirs ) ).length;
		} , { timeout: 20_000 } ).toBe( 7 );

		// Once the link has ended nothing of it is open, and linked again it is there again.
		expect( await unlink( owner , id ) ).toBe( "" );
		await expect.poll( () => sidesOf( page ) , { timeout: 20_000 } ).toEqual( [] );
		expect( await listed( theirs ) ).toEqual( [ "both" , "here-a" , "here-b" , "here-c" ] );
		expect( await read( sams , "there-a" ) ).toBe( "Second" );
		expect( [ sam , other ].includes( guest ) ).toBe( false );
		await link( owner , here , there , ALL );
		await expect.poll( async () => {
			await owner.evaluate( () => Sharing.keepUp( Page.current ) );
			return ( await listed( theirs ) ).length;
		} , { timeout: 20_000 } ).toBe( 7 );
		expect( await page.evaluate( () => Page.current.sides[ 0 ].me.id ) ).toBe( guest );
	});
});

test( "changes that wait go to the instance of their doc" , async ( { owner , browser , host } ) => {
	await together( { owner , browser , host } , "Olga" , async ( { page } ) => {
		const { there , here , sam } = await begin( owner , "Waiting" , false );
		const offline = "offline: edit";
		await settle( owner , "cards" , `new_docs: {encryption: end-to-end}\n${offline}` );
		await agree( owner );
		await link( owner , here , there , ALL );
		await page.reload();
		await agree( page );
		const theirs = await frameOf( page );
		await page.evaluate( () => { Page.current.hears = true; } );
		const guest = await page.evaluate( () => Page.current.sides[ 0 ].me.id );
		const sams = await open( owner , host , sam );
		await agree( owner );
		const group = await run( sams , ( guest ) => host.groups.create( "Board" , [ { account: guest , can: "change" } ] ).then( ( { id } ) => id ) , guest );
		expect( await make( sams , "wait-there" , { group } ) ).toBe( "" );
		expect( await make( theirs , "wait-here" ) ).toBe( "" );
		await expect.poll( () => listed( theirs ) ).toEqual( [ "wait-here" , "wait-there" ] );

		const modes = await page.evaluate( () => Sides.all( Page.current ).map( ( { collections } ) => collections.find( ( { name } ) => name === "cards" ).offline ) );
		expect( modes ).toEqual( [ "edit" , "edit" ] );
		await goAway( page );
		const set = ( id , title ) => run( theirs , ( id , title ) => host.docs.set( "cards" , id , { title } ).then( ( { waiting } ) => waiting ?? false ) , id , title );
		expect( await set( "wait-here" , "One" ) ).toBe( true );
		expect( await set( "wait-there" , "Two" ) ).toBe( true );
		expect( await read( theirs , "wait-there" ) ).toBe( "Two" );
		expect( await page.evaluate( () => Waiting.list( Page.current ).length ) ).toBe( 2 );
		// The newest one is on the other side.
		expect( await page.evaluate( () => Undo.press( "undo" ) ) ).toBe( true );
		expect( await read( theirs , "wait-there" ) ).toBe( "wait-there" );
		expect( await set( "wait-there" , "Three" ) ).toBe( true );
		await comeBack( page );
		await isSent( page );
		expect( await read( sams , "wait-there" ) ).toBe( "Three" );
		expect( await read( theirs , "wait-here" ) ).toBe( "One" );
	});
});

test( "the owner links two instances, and ends it" , async ( { owner , host } ) => {
	await second( owner , "Partner" );
	await owner.goto( `${host.address}/_host/instances` );
	const main = owner.locator( "main" );
	await main.getByRole( "button" , { name: "Link two instances" } ).click();
	await main.getByLabel( "The other instance" ).selectOption( { label: "Partner" } );
	await main.getByRole( "button" , { name: "See what will happen" } ).click();
	await expect( main ).toContainText( "Partner" );
	await main.getByRole( "button" , { name: "Save the link" } ).click();
	await expect( owner.locator( "#manage-said" ) ).toContainText( "The link is saved." );
	const row = main.getByRole( "button" , { name: /Partner/ } ).last();
	await row.click();
	await main.getByRole( "button" , { name: "End the link" } ).click();
	// The first press only asks.
	await main.getByRole( "button" , { name: "Press again" } ).click();
	await expect.poll( () => owner.evaluate( async () => ( await Transport.send( "links_between.list" ) ).items.length ) ).toBe( 0 );
});
