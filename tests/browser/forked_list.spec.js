// A removed device and a dishonest host: the list of devices goes on from before the removal, with more
// versions than this browser has seen. The person signs in again there with the recovery key.
import { expect , isOpen , signIn , test , typeKey } from "./fixtures.js";
test.use( { isAlone: "forked_list" } );
test.setTimeout( 200_000 );

const install = ( evil ) => {
	if ( window !== top ) return;
	const put = () => {
		if ( typeof Transport !== "object" || window.lying ) return;
		window.lying = true;
		window.asked = [];
		const { show } = Ask;
		Ask.show = async function( heading , text , ...rest ) { const all = JSON.parse( localStorage.asked ?? "[]" ); all.push( heading ); localStorage.asked = JSON.stringify( all ); return true; };
		const { send } = Transport;
		const state = () => JSON.parse( localStorage.evil ?? "null" ) ?? evil;
		Transport.send = async function( verb , input = {} , ...rest ) {
			if ( verb === "owner.save" ) {
				const now = state();
				now.versions.push( { text: input.list , signature: input.signature } );
				now.records = [ ...now.records ?? [] , ...input.holders ];
				localStorage.evil = JSON.stringify( now );
				return {};
			}
			if ( verb !== "owner.read" ) return send.call( this , verb , input , ...rest );
			const real = await send.call( this , verb , {} , ...rest );
			const now = state();
			const list = JSON.parse( now.versions.at( -1 ).text );
			const secret = Crypt.fromBase64( now.secret );
			const own = now.records?.find( ( one ) => one.id === real.device );
			let holder = own ?? null;
			if ( !own && real.holder ) holder = { ...real.holder , key: Crypt.base64( Crypt.sealBox( Crypt.fromBase64( real.holders.find( ( one ) => one.id === real.holder.id ).box ) , "owner.key" , [ list.key_number , real.holder.id ] , secret ) ) };
			return { ...real , ...now.found , device: real.device , versions: now.versions.slice( ( input.from ?? 1 ) - 1 ) , holder , holders: list.holders.map( ( one ) => ( { gone: false , ...real.holders.find( ( two ) => two.id === one.id ) ?? now.records?.find( ( two ) => two.id === one.id ) ?? { id: one.id , box: "" } , gone: false } ) ) , is_due: false };
		};
	};
	if ( document.readyState === "loading" ) addEventListener( "DOMContentLoaded" , put , { once: true } ); else put();
};

for ( const kind of [ "honest" , "shorter" , "longer" ] ) test( `the list goes on from before a removal, ${kind}` , async ( { page , host } ) => {
	await signIn( page , await host.link() );
	await isOpen( page );
	const recovery = await page.evaluate( ( hex ) => Recovery.write( Uint8Array.from( hex.match( /../g ) , ( one ) => Number.parseInt( one , 16 ) ) ) , Buffer.from( host.client.recovery ).toString( "hex" ) );
	// What the removed device knew, and what the host had then.
	const evil = await page.evaluate( async () => {
		const { versions , accounts , owner_texts , wraps , pick } = await Transport.send( "owner.read" , { from: 1 } );
		return { secret: Crypt.base64( Owner.secret ) , versions , found: { accounts , owner_texts , wraps , pick } };
	});
	// The person removes the device: a new secret for all others.
	await page.evaluate( async () => { await Owner.open(); await Owner.renew( () => false , [] , true ); } );
	const seen = await page.evaluate( () => Firsts.of( "devices" , "owner" ) );
	if ( kind === "longer" ) evil.versions = await page.evaluate( async ( [ evil , most ] ) => {
		const all = [ ...evil.versions ];
		while ( all.length < most ) {
			const last = all.at( -1 );
			const list = JSON.parse( last.text );
			const { text , signature } = await Owner.write( { ...list , number: list.number + 1 , previous: Crypt.hashText( last.text ) } , Crypt.fromBase64( evil.secret ) );
			all.push( { text , signature } );
		}
		return all;
	} , [ evil , seen.number + 2 ] );
	await page.context().clearCookies();
	if ( kind !== "honest" ) await page.addInitScript( install , evil );
	else await page.addInitScript( () => { if ( window === top ) addEventListener( "DOMContentLoaded" , () => { const { show } = Ask; Ask.show = async ( heading ) => { localStorage.asked = JSON.stringify( [ ...JSON.parse( localStorage.asked ?? "[]" ) , heading ] ); return true; }; } , { once: true } ); } );
	await typeKey( page , host.address , recovery );
	const got = await page.locator( ".shell-app" ).first().waitFor( { timeout: 20_000 } ).then( () => "in" , () => "out" );
	const said = await page.evaluate( async ( stolen ) => ( { problem: document.getElementById( "problem" )?.textContent.trim() , asked: JSON.parse( localStorage.asked ?? "[]" ) , isOpen: await Owner.open().then( () => Owner.isOpen , ( error ) => error.code ) , hasStolen: Owner.secret ? Crypt.base64( Owner.secret ) === stolen : null , number: Owner.version?.number } ) , evil.secret );
	const isAsked = said.asked.some( ( heading ) => heading.includes( "another list of your devices" ) );
	expect( got ).toBe( "in" );
	expect( { isAsked , hasStolen: said.hasStolen } ).toEqual( { isAsked: kind !== "honest" , hasStolen: kind !== "honest" } );
});
