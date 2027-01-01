// Somebody who is there twice becomes one person, and two again. A third one has a board with them all
// the time, and is asked nothing.
import { another , expect , frameOf , invite , isOpen , join , test } from "./fixtures.js";
import { set } from "./moving.js";
import { answering , make , openApp , read , run , settle , share , together } from "./share.js";

const copiesOf = ( frame , id ) => run( frame , ( id ) => host.docs.copies( "cards" , id ).then( ( { items } ) => items.map( ( { data } ) => data.title ).join( "," ) ) , id );
const isAsked = ( page ) => page.evaluate( () => document.querySelector( "#ask[open]" ) !== null );

// begin has the owner sign it, and gives what the preview said.
const begin = ( owner , from , into , more = {} ) => owner.evaluate( async ( [ from , into , more ] ) => {
	await Owner.open();
	const wanted = { from , into , ...more };
	const plan = await Transport.send( "unions.plan" , wanted );
	await Union.start( wanted , plan );
	return { asks: plan.asks , both: plan.both.length , alone: plan.alone , docs: plan.both.reduce( ( sum , { docs } ) => sum + docs , 0 ) };
} , [ from , into , more ] );

// Another test on the same host leaves a merge of its own, of other people.
const stageOf = ( owner , name ) => owner.evaluate( async ( name ) => ( await Transport.send( "unions.list" ) ).items.find( ( one ) => one.name === name )?.stage ?? "" , name );
const keepUp = ( page ) => page.evaluate( () => Union.keepUp() );

const apart = ( owner ) => owner.evaluate( async () => {
	const { items } = await Transport.send( "unions.list" );
	const plan = await Transport.send( "unions.plan" , { apart: items[ 0 ].id } );
	await Union.apart( plan );
	return plan.both.flatMap( ( { shared } ) => shared.map( ( { collection } ) => collection ) );
});

// backLink makes the link with which the owner brings somebody back.
const backLink = ( owner , account ) => owner.evaluate( async ( account ) => ( await Person.restore( await Transport.send( "everyone.look" , { account } ) ) ).link , account );

async function comeBack( page , link ) {
	await page.goto( link );
	await page.locator( "#sign-in-button" ).click();
	await page.locator( "#recovery-saved" ).click();
	await page.locator( "#passkey-later" ).click();
	await page.locator( ".shell-app" ).first().waitFor();
	await isOpen( page );
}

test( "two people are merged, taken apart and merged again" , async ( { owner , browser , host } ) => {
	test.setTimeout( 240_000 );
	await together( { owner , browser , host } , "Trial" , async ( { page: old , mine , theirs , sam , other: goes } ) => {
		await settle( owner , "cards" , "new_docs: {encryption: end-to-end}\njoin_saves: 0s" );
		const link = await invite( owner , host );
		await another( browser , async ( page ) => {
			await join( page , link , "Alex" );
			await isOpen( page );
			await owner.evaluate( () => Letting.vouch() );
			const frame = await openApp( page , host );
			const stays = await page.evaluate( () => Page.current.me.id );
			mine = await openApp( owner , host );

			expect( await make( theirs , "own" ) ).toBe( "" );
			expect( await set( theirs , "own" , "Second" ) ).toBe( "" );
			expect( await make( theirs , "later" ) ).toBe( "" );
			expect( await make( mine , "board" ) ).toBe( "" );
			await answering( owner , "yes" , () => share( mine , "board" , [ { account: goes , can: "change" } ] ) );
			expect( await set( theirs , "board" , "Trial" ) ).toBe( "" );
			expect( await make( frame , "mine" ) ).toBe( "" );

			expect( await begin( owner , goes , stays ) ).toEqual( { asks: false , both: 1 , alone: [] , docs: 2 } );
			expect( await stageOf( owner , "Trial" ) ).toBe( "given" );
			expect( await read( frame , "own" ) ).toBe( "not_found" );
			await keepUp( page );
			expect( await stageOf( owner , "Trial" ) ).toBe( "done" );
			await expect.poll( () => read( frame , "own" ) ).toBe( "Second" );
			expect( await copiesOf( frame , "own" ) ).toBe( "own" );
			expect( await read( frame , "board" ) ).toBe( "Trial" );
			expect( await set( frame , "own" , "Third" ) ).toBe( "" );
			expect( await set( frame , "board" , "Alex" ) ).toBe( "" );
			await expect.poll( () => read( mine , "board" ) ).toBe( "Alex" );
			expect( await set( mine , "board" , "Sam" ) ).toBe( "" );
			await expect.poll( () => read( frame , "board" ) ).toBe( "Sam" );
			expect( [ await isAsked( owner ) , await isAsked( page ) ] ).toEqual( [ false , false ] );
			// Whoever went is signed in nowhere any more.
			await old.goto( `${host.address}/` );
			await expect.poll( () => old.evaluate( () => document.body.innerText ) ).toMatch( /This browser was signed out|^Sign in/ );

			expect( await answering( page , "yes" , () => share( frame , "later" , [ { account: sam , can: "read" } ] ) ) ).toHaveLength( 2 );
			await expect.poll( () => read( mine , "later" ) ).toBe( "later" );
			expect( await apart( owner ) ).toEqual( [ "cards" ] );
			await keepUp( page );
			expect( await stageOf( owner , "Trial" ) ).toBe( "returned" );
			await expect.poll( () => read( frame , "own" ) ).toBe( "not_found" );
			expect( await read( frame , "mine" ) ).toBe( "mine" );
			await expect.poll( () => read( mine , "later" ) ).toBe( "not_found" );

			await comeBack( old , await backLink( owner , goes ) );
			expect( await stageOf( owner , "Trial" ) ).toBe( "" );
			const again = await openApp( old , host );
			expect( await read( again , "own" ) ).toBe( "Third" );
			expect( await copiesOf( again , "own" ) ).toBe( "Second,own" );
			expect( await read( again , "later" ) ).toBe( "later" );
			expect( await read( again , "board" ) ).toBe( "Sam" );
			expect( await read( again , "mine" ) ).toBe( "not_found" );
			expect( await set( again , "own" , "Fourth" ) ).toBe( "" );
			expect( await set( again , "board" , "Back" ) ).toBe( "" );
			await expect.poll( () => read( mine , "board" ) ).toBe( "Back" );

			await begin( owner , goes , stays );
			await keepUp( page );
			expect( await stageOf( owner , "Trial" ) ).toBe( "done" );
			// A browser that was closed checks all of it from the start.
			await page.reload();
			const fresh = await frameOf( page );
			for ( const [ id , title ] of [ [ "own" , "Fourth" ] , [ "later" , "later" ] , [ "board" , "Back" ] , [ "mine" , "mine" ] ] ) await expect.poll( () => read( fresh , id ) ).toBe( title );
			expect( await copiesOf( fresh , "own" ) ).toBe( "Third,Second,own" );
			expect( [ await isAsked( owner ) , await isAsked( page ) ] ).toEqual( [ false , false ] );
		});
	});
});

test( "two people whom the owner cannot bring back both say yes" , async ( { owner , browser , host } ) => {
	test.setTimeout( 240_000 );
	await together( { owner , browser , host } , "Pat" , async ( { page: old , theirs , other: goes } ) => {
		const link = await invite( owner , host );
		await another( browser , async ( page ) => {
			await join( page , link , "Kit" );
			await isOpen( page );
			const pick = ( host ) => owner.evaluate( async ( host ) => {
				await Owner.open();
				const last = ( await Security.all( await Transport.send( "security.read" ) ) ).at( -1 );
				await Transport.send( "security.save" , await Picks.write( { host , instances: [] , people: [] } , last , Owner.version.list.key_number , Owner.secret ) );
			} , host );
			await owner.evaluate( () => Letting.vouch() );
			await pick( { level: "balanced" , owner_recovery: "off" } );
			try {
				const frame = await openApp( page , host );
				const stays = await page.evaluate( () => Page.current.me.id );
				await openApp( owner , host );
				expect( await make( theirs , "pats" ) ).toBe( "" );

				expect( ( await begin( owner , goes , stays ) ).asks ).toBe( true );
				expect( await stageOf( owner , "Pat" ) ).toBe( "asked" );
				await keepUp( page );
				expect( await stageOf( owner , "Pat" ) ).toBe( "asked" );
				await answering( old , "no" , () => keepUp( old ) );
				expect( await stageOf( owner , "Pat" ) ).toBe( "" );
				expect( await read( theirs , "pats" ) ).toBe( "pats" );

				await begin( owner , goes , stays );
				await answering( old , "yes" , () => keepUp( old ) );
				expect( await stageOf( owner , "Pat" ) ).toBe( "given" );
				expect( await read( frame , "pats" ) ).toBe( "not_found" );
				await answering( page , "yes" , () => keepUp( page ) );
				expect( await stageOf( owner , "Pat" ) ).toBe( "done" );
				await expect.poll( () => read( frame , "pats" ) ).toBe( "pats" );
			} finally {
				await pick( { level: "balanced" } );
			}
		});
	});
});

test( "the owner merges two people from the page of one" , async ( { owner , browser , host } ) => {
	await together( { owner , browser , host } , "Ray" , async ( { other } ) => {
		const link = await invite( owner , host );
		await another( browser , async ( page ) => {
			await join( page , link , "Roy" );
			await isOpen( page );
			await owner.evaluate( () => Letting.vouch() );
			await owner.goto( `${host.address}/_host/people` );
			await isOpen( owner );
			await owner.evaluate( ( account ) => Manage.enter( () => Person.show( account ) ) , other );
			const card = owner.locator( ".card" , { has: owner.getByRole( "heading" , { name: "Make them one with somebody else" } ) } );
			await card.locator( "select" ).selectOption( { label: "Roy · Home" } );
			await card.getByRole( "button" , { name: "See what will happen" } ).click();
			const main = owner.locator( "main" );
			await expect( main ).toContainText( "Before it happens" );
			await main.getByRole( "button" , { name: "Make them one" , exact: true } ).click();
			await expect.poll( () => stageOf( owner , "Ray" ) ).toBe( "given" );
			await page.evaluate( () => Union.keepUp() );
			await expect.poll( () => stageOf( owner , "Ray" ) ).toBe( "done" );
		});
	});
});
