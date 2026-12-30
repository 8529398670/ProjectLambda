// Screens where the person picks somebody or a group by a name, while the host swaps two that this browser
// knows, or gives somebody a name that looks like another one.
import { expect , isOpen , test } from "./fixtures.js";
import { answering , make , openApp , read , run , share , together } from "./share.js";
import { asked , lie } from "./lying.js";
test.use( { isAlone: "names" } );
test.setTimeout( 300_000 );

const warned = ( texts ) => texts.filter( ( text ) => text.includes( "known here" ) );
// The person says no to what warns about a name.
const wary = ( page ) => page.evaluate( () => { window.says = "wary"; } );

test( "remove Blake in the panel of a doc, and the host swaps Alex and Blake" , async ( { owner , browser , host } ) => {
	await together( { owner , browser , host } , "Alex1" , async ( { other: alex } ) => {
		await together( { owner , browser , host } , "Blake1" , async ( { mine , other: blake } ) => {
			await make( mine , "t1" );
			await answering( owner , "yes" , () => share( mine , "t1" , [ { account: alex , can: "read" } , { account: blake , can: "read" } ] ) );
			await openApp( owner , host );
			await lie( owner , { [ alex ]: "Blake1" , [ blake ]: "Alex1" } );
			await owner.evaluate( () => { SharingPanel.ofDoc( Page.current , Docs.collection( Page.current , { collection: "cards" } ) , "t1" ); } );
			const button = owner.getByRole( "button" , { name: /Blake1/ } );
			await button.first().waitFor();
			await wary( owner );
			await button.first().click();
			await owner.waitForTimeout( 3000 );
			const now = await owner.evaluate( async () => { const { members } = await Sharing.access( Page.current , Docs.collection( Page.current , { collection: "cards" } ) , "t1" ); return members.map( ( { account } ) => account ); } );
			await owner.evaluate( () => document.getElementById( "sharing" ).close() );
			expect( warned( await asked( owner ) ) ).toHaveLength( 1 );
			expect( [ now.includes( alex ) , now.includes( blake ) ] ).toEqual( [ true , true ] );
		});
	});
});

// Two groups with a doc in each.
const groups = async ( mine , n ) => {
	const club = await run( mine , ( n ) => host.groups.create( `Club${n}` ) , n );
	const family = await run( mine , ( n ) => host.groups.create( `Family${n}` ) , n );
	await make( mine , `club-${n}` , { group: club.id } );
	await make( mine , `family-${n}` , { group: family.id } );
	return { club: club.id , family: family.id , names: { [ club.id ]: `Family${n}` , [ family.id ]: `Club${n}` } };
};

test( "add Alex to Club in the panel, and the host swaps Club and Family" , async ( { owner , browser , host } ) => {
	await together( { owner , browser , host } , "Alex2" , async ( { page , mine , other: alex } ) => {
		const { names } = await groups( mine , 2 );
		await openApp( owner , host );
		await owner.evaluate( () => Sharing.groups( Page.current ) );
		await lie( owner , names );
		await owner.evaluate( () => { SharingPanel.groups( Page.current ); } );
		await owner.locator( "#sharing-list" ).getByText( "Club2" ).click();
		const field = owner.locator( "#sharing-list host-people input" );
		await field.fill( "Alex2" );
		await owner.waitForTimeout( 1200 );
		await owner.keyboard.press( "ArrowDown" );
		await owner.keyboard.press( "Enter" );
		await wary( owner );
		await owner.locator( "#sharing-list" ).getByRole( "button" , { name: "Share" , exact: true } ).click();
		await owner.waitForTimeout( 3000 );
		expect( warned( await asked( owner ) ).join( "" ) ).toContain( "Club2 (known here as Family2)" );
		const theirs = await openApp( page , host );
		expect( [ await read( theirs , "club-2" ) , await read( theirs , "family-2" ) ] ).toEqual( [ "not_found" , "not_found" ] );
	});
});

test( "invite somebody into Club, and the host swaps Club and Family" , async ( { owner , browser , host } ) => {
	await together( { owner , browser , host } , "Alex3" , async ( { mine } ) => {
		const { names } = await groups( mine , 3 );
		await openApp( owner , host );
		await owner.evaluate( () => Sharing.groups( Page.current ) );
		await lie( owner , names );
		await owner.goto( `${host.address}/_host/people` );
		await isOpen( owner );
		await owner.getByRole( "button" , { name: /Invite/ } ).first().click();
		await owner.getByLabel( "Club3" ).check();
		await wary( owner );
		await owner.locator( "#manage-body form button.btn-primary, #manage-body form button[type=submit]" ).last().click();
		await expect.poll( async () => warned( await asked( owner ) ).join( "" ) ).toContain( "Club3 (known here as Family3)" );
		await expect( owner.locator( "#manage-body input.shell-link" ) ).toHaveCount( 0 );
	});
});

test( "a view link for Club, and the host swaps Club and Family" , async ( { owner , browser , host } ) => {
	await together( { owner , browser , host } , "Alex4" , async ( { mine } ) => {
		const { names } = await groups( mine , 4 );
		await openApp( owner , host );
		await owner.evaluate( () => Sharing.groups( Page.current ) );
		await lie( owner , names );
		const frame = await openApp( owner , host );
		await wary( owner );
		expect( await run( frame , () => host.links.make( { group: "Club4" , collections: [ "cards" ] } ) ) ).toBe( "not_allowed" );
		expect( warned( await asked( owner ) ).join( "" ) ).toContain( "Club4 (known here as Family4)" );
	});
});

for ( const [ kind , real , shown ] of [ [ "the same name" , "Alex5a" , "Alex5a" ] , [ "a sign that nobody sees" , "Alex5b" , "Alex5b\u200b" ] , [ "a space of another kind" , "Alex 5c" , "Alex\u00a05c" ] , [ "letters of another alphabet" , "Alex5d" , "\u0410l\u0435x5d" ] , [ "a list" , "Alex5e" , [ "Alex5e" ] ] , [ "said to be everyone" , "Alex5f" , "Alex5f" ] ] ) test( `a new person is called like Alex: ${kind}` , async ( { owner , browser , host } ) => {
	await together( { owner , browser , host } , real , async ( { mine , other: alex } ) => {
		await make( mine , "known5" + real.replace( " " , "" ) );
		await answering( owner , "yes" , () => share( mine , "known5" + real.replace( " " , "" ) , [ { account: alex , can: "read" } ] ) );
		await together( { owner , browser , host } , "Mallory" + real.replace( " " , "" ) , async ( { page , mine , other: mallory } ) => {
			await make( mine , "secret5" + real.replace( " " , "" ) );
			await lie( owner , { [ mallory ]: shown } , kind === "said to be everyone" ? { [ mallory ]: { is_everyone: true } } : {} );
			const frame = await openApp( owner , host );
			await owner.evaluate( () => { window.says = "wary"; } );
			const id = `secret5${real.replace( " " , "" )}`;
			const result = await run( frame , ( id , account ) => host.people.byId( [ account ] ).then( () => host.docs.share( "cards" , id , [ { account , can: "read" } ] ) ).then( () => "shared" ) , id , mallory );
			expect( result ).not.toBe( "shared" );
			// A name that is no text is refused.
			if ( kind !== "a list" ) expect( warned( await asked( owner ) ).length ).toBeGreaterThan( 0 );
			expect( await read( await openApp( page , host ) , id ) ).toBe( "not_found" );
		});
	});
});

test( "a page makes a second group with a name that is taken" , async ( { owner , browser , host } ) => {
	await together( { owner , browser , host } , "Alex7" , async ( { mine } ) => {
		await run( mine , () => host.groups.create( "Family7" ) );
		await run( mine , () => host.groups.create( "Family7" ) );
		const names = await owner.evaluate( () => [ ...Called.doubts.values() ].map( ( { name } ) => name ) );
		expect( names ).toEqual( [ "Family7" ] );
	});
});
