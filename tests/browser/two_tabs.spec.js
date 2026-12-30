// Two tabs of one browser sign in, sign out or save at the same moment.
import { expect , isOpen , signIn , test } from "./fixtures.js";
import { make , openApp } from "./share.js";
test.use( { isAlone: "two_tabs" } );
test.setTimeout( 200_000 );
const state = ( page ) => page.evaluate( async () => {
	const now = await Device.read();
	return { hasKeys: Boolean( now?.lock && now?.sign ) , fields: now && Object.keys( now ).sort().join() , seen: await Firsts.of( "devices" , "owner" ).then( ( one ) => one?.number ?? null , ( error ) => String( error ) ) };
});
for ( const kind of [ "one after the other" , "at once" , "the first answer comes late" ] ) test( `two tabs sign in, ${kind}` , async ( { page , context , host } ) => {
	await signIn( page , await host.link() );
	await isOpen( page );
	await make( await openApp( page , host ) , `t-${kind.replaceAll( " " , "-" )}` );
	const before = await state( page );
	await context.clearCookies();
	const other = await context.newPage();
	await page.goto( await host.link() );
	await other.goto( await host.link() );
	const problems = [];
	for ( const one of [ page , other ] ) one.on( "console" , ( said ) => { if ( said.type() === "error" ) problems.push( said.text().slice( 0 , 200 ) ); } );
	for ( const one of [ page , other ] ) await one.locator( "#sign-in-button" ).waitFor();
	if ( kind === "the first answer comes late" ) await page.evaluate( () => {
		const { send } = Second;
		Second.send = async function( ...rest ) { const answer = await send.apply( this , rest ); while ( !localStorage.go ) await new Promise( ( done ) => { setTimeout( done , 50 ); } ); return answer; };
	});
	const press = ( one ) => one.locator( "#sign-in-button" ).click();
	const inside = ( one ) => one.locator( ".shell-app" ).first().waitFor( { timeout: 12_000 } ).then( () => "in" , () => "out" );
	if ( kind === "one after the other" ) { await press( page ); await inside( page ); await press( other ); } else await Promise.all( [ press( page ) , press( other ) ] );
	const got = [];
	if ( kind === "the first answer comes late" ) { got.push( await inside( other ) ); await other.evaluate( () => { localStorage.go = "1"; } ); await page.waitForTimeout( 3000 ); }
	got.push( ...await Promise.all( [ page , other ].map( inside ) ) );
	const said = await Promise.all( [ page , other ].map( ( one ) => one.locator( "#problem" ).textContent().catch( () => "" ) ) );
	// If it cannot tell who the newer keys are for, the tab begins anew, and what is asked of it ends with that.
	let after;
	await expect( async () => { after = await state( other ); } ).toPass( { timeout: 30_000 } );
	// What the person can still do in this browser: open it, use a new link, type the recovery key.
	const later = await context.newPage();
	const look = () => later.evaluate( () => ( { screen: [ ...document.querySelectorAll( "[id^=screen-]" ) ].filter( ( one ) => one.checkVisibility() ).map( ( one ) => one.id ) , problem: document.getElementById( "problem" )?.textContent.trim() } ) );
	await later.goto( host.address );
	const then = [ await inside( later ) , await look() ];
	const again = [];
	for ( const cookies of [ "kept" , "cleared" ] ) {
		if ( cookies === "cleared" ) await context.clearCookies();
		await later.goto( "about:blank" );
		await later.goto( await host.link() );
		const isPressed = await later.locator( "#sign-in-button" ).click( { timeout: 10_000 } ).then( () => true , () => false );
		again.push( [ cookies , isPressed , await inside( later ) , await look() ] );
	}
	const all = JSON.stringify( { before , got , said , after , then , again , last: await state( later ) , problems } );
	expect( after.hasKeys , all ).toBe( true );
	// Whoever was signed in stays that or can sign in again, and what the browser remembers opens.
	expect( again.at( -1 )[ 2 ] , all ).toBe( "in" );
	expect( ( await state( later ) ).seen , all ).toBeGreaterThanOrEqual( before.seen );
});
