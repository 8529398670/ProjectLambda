// A whole instance goes into another one: groups, what everybody has, people, and docs that somebody
// shared one by one.
import { expect , frameOf , test } from "./fixtures.js";
import { left , second , set } from "./moving.js";
import { allow , make , read , run , settle , share , together } from "./share.js";

test.use( { isAlone: "instance_merge" } );
test.setTimeout( 120_000 );

for ( const isReadable of [ false , true ] ) test( `an instance goes into another one with ${isReadable ? "host-readable" : "end-to-end"} docs` , async ( { owner , browser , host } ) => {
	await together( { owner , browser , host , isReadable } , "Ines" , async ( { page , mine , theirs , sam , other } ) => {
		if ( isReadable ) await allow( owner );
		const mode = `new_docs: {encryption: ${isReadable ? "host-readable" : "end-to-end"}}`;
		await settle( owner , "cards" , `new_docs: {encryption: ${isReadable ? "host-readable" : "end-to-end"}, seen_by: everyone, others_can: change}` );
		await owner.evaluate( () => Sharing.keepUp( Page.current ) );
		await owner.reload();
		await page.reload();
		const [ sams , ines ] = [ await frameOf( owner ) , await frameOf( page ) ];
		if ( isReadable ) for ( const one of [ owner , page ] ) await allow( one );
		// The person is told once that others will see it.
		const agree = ( one ) => one.evaluate( () => { const { show } = Ask; window.questions = []; Ask.show = ( ...all ) => { window.questions.push( `${all[ 0 ]} ${all[ 1 ]}` ); return Ask.isHeld ? show.apply( Ask , all ) : Promise.resolve( true ); }; } );
		await agree( owner );
		await agree( page );
		expect( await make( ines , "all" ) ).toBe( "" );
		await settle( owner , "cards" , mode );
		await owner.reload();
		await page.reload();
		await agree( owner );
		await agree( page );
		const [ first , their ] = [ await frameOf( owner ) , await frameOf( page ) ];
		expect( await read( first , "all" ) ).toBe( "all" );
		const group = await run( first , ( other ) => host.groups.create( "Crew" , [ { account: other , can: "change" } ] ).then( ( { id } ) => id ) , other );
		expect( await make( first , "crews" , { group } ) ).toBe( "" );
		expect( await make( their , "single" ) ).toBe( "" );
		expect( await share( their , "single" , [ { account: sam , can: "change" } ] ) ).toHaveLength( 2 );
		expect( await make( their , "alone" ) ).toBe( "" );
		expect( await make( first , "sams" ) ).toBe( "" );

		const there = await second( owner , "Joined" );
		const samThere = await owner.evaluate( ( there ) => InstanceList.makeAccount( there , "Sam" , "owner" ) , there );
		const from = await owner.evaluate( () => Page.current.instance.id );
		expect( await owner.evaluate( ( [ from , there ] ) => InstanceMerge.start( from , there ) , [ from , there ] ) ).toEqual( [] );
		await owner.evaluate( () => Carrying.keepUp( Page.current ) );
		await expect.poll( async () => {
			for ( const one of [ page , owner ] ) await one.evaluate( () => Carrying.keepUp() ).catch( () => {} );
			return ( await left( owner ) ).map( ( { name , state , problem } ) => `${name} ${state} ${problem ?? ""}` );
		} , { timeout: 60_000 } ).toEqual( [] );
		const holds = await owner.evaluate( async ( from ) => ( await Transport.send( "instances.all" ) ).items.find( ( { id } ) => id === from ) , from );
		expect( [ holds.people , holds.docs ] ).toEqual( [ 0 , 0 ] );

		const openThere = async ( one , known = null ) => {
			await one.goto( `${host.address}/` );
			await one.waitForFunction( () => typeof Transport === "object" && typeof Switch === "object" );
			await agree( one );
			const account = known ?? await one.evaluate( async ( there ) => ( await Transport.send( "accounts.list" ) ).items.find( ( one ) => one.instance.id === there ).id , there );
			await one.evaluate( ( account ) => { Switch.open( account , "/test" ); } , account );
			await one.waitForFunction( ( account ) => Page.current?.me.id === account , account );
			return frameOf( one );
		};
		const inesThere = await openThere( page );
		const samsThere = await openThere( owner , samThere );
		if ( isReadable ) for ( const one of [ owner , page ] ) await one.evaluate( () => Docs.allow( Page.current , Docs.collection( Page.current , { collection: "cards" } ) ) );
		await owner.evaluate( () => Sharing.keepUp( Page.current ) );
		for ( const id of [ "all" , "crews" , "single" , "alone" ] ) await expect.poll( () => read( inesThere , id ) ).toBe( id );
		await expect.poll( () => read( samsThere , "crews" ) ).toBe( "crews" );
		// What everybody or one person had comes back once its owner says so.
		await page.evaluate( () => Sharing.keepUp( Page.current ) );
		await expect.poll( () => page.evaluate( () => window.questions.join( "\n" ) ) ).toContain( "Share these docs again?" );
		for ( const id of [ "all" , "single" ] ) await expect.poll( () => read( samsThere , id ) ).toBe( id );
		expect( await page.evaluate( async () => ( await Docs.ask( Page.current , "docs.shared_before" , {} ) ).items ) ).toEqual( [] );
		// The owner has one account there, as before.
		expect( await owner.evaluate( async () => ( await Transport.send( "accounts.list" ) ).items.length ) ).toBe( 1 );
		expect( await read( samsThere , "sams" ) ).toBe( "sams" );
		expect( await read( samsThere , "alone" ) ).toBe( "not_found" );
		expect( await set( inesThere , "all" , "Ours" ) ).toBe( "" );
		await expect.poll( () => read( samsThere , "all" ) ).toBe( "Ours" );
	});
});

test( "the owner starts it from the page of the instance" , async ( { owner , host } ) => {
	// It has no apps, and the other one has one.
	const there = await owner.evaluate( async () => ( await Transport.send( "instances.make" , { name: "Shown" } ) ).instance.id );
	await owner.evaluate( ( there ) => InstanceList.makeAccount( there , "Sam" , "owner" ) , there );
	await second( owner , "Empty" );
	await owner.goto( `${host.address}/_host/instances` );
	await owner.locator( "main" ).getByRole( "button" , { name: "Empty" } ).click();
	const card = owner.locator( ".card" , { has: owner.getByRole( "heading" , { name: "Merge into another instance" } ) } );
	await card.getByLabel( "The instance that stays" ).selectOption( { label: "Shown" } );
	await card.getByRole( "button" , { name: "See what will happen" } ).click();
	const main = owner.locator( "main" );
	await expect( main ).toContainText( "0 people go to Shown" );
	await main.getByRole( "button" , { name: "Make them one" , exact: true } ).click();
	await expect( owner.locator( "body" ) ).toContainText( "It has begun." );
	expect( await left( owner ) ).toEqual( [] );
	expect( await owner.evaluate( async ( there ) => ( await Transport.send( "instances.all" ) ).items.find( ( { id } ) => id === there ).apps.length , there ) ).toBe( 1 );
});
