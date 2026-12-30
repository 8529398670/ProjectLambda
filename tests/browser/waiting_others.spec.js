// Changes wait in one tab while somebody else signs in in another.
import { another , expect , invite , isOpen , join , linkOf , signIn , test } from "./fixtures.js";
import { allow , make , openApp , read , run , settle } from "./share.js";
test.use( { isAlone: "waiting_others" } );
test.setTimeout( 120_000 );
for ( const [ kind , id ] of [ [ "end-to-end" , "one" ] , [ "host-readable" , "two" ] ] ) test( `changes wait for whoever made them, ${kind}` , async ( { owner , browser , host } ) => {
	await settle( owner , "cards" , `new_docs: {encryption: ${kind}}` );
	const link = await invite( owner , host );
	await another( browser , async ( theirs ) => {
		await join( theirs , link , "Blake" );
		const again = await linkOf( theirs , host );
		const mine = await openApp( owner , host );
		if ( kind === "host-readable" ) await allow( owner );
		await make( mine , id );
		// Only this tab is away.
		await owner.evaluate( () => {
			window.exchange = Connection.exchange;
			Connection.exchange = () => { throw new NotConnected( Transport.failed( 0 , "offline" , "away" , { source: "browser" } ) ); };
			return Away.check().then( () => {} , () => {} );
		});
		await run( mine , ( id ) => host.docs.set( "cards" , id , { title: "Written while away" } ) , id );
		const states = () => owner.evaluate( () => [ ...Waiting.entries.values() ].map( ( { state , why , said } ) => [ state , why , said ].filter( Boolean ).join( " " ) ) );
		expect( await states() ).toEqual( [ "waiting" ] );
		const tab = await owner.context().newPage();
		await tab.goto( again );
		await tab.locator( "#sign-in-button" ).click();
		await tab.locator( ".shell-app" ).first().waitFor();
		await isOpen( tab );
		await owner.evaluate( async () => {
			Connection.exchange = window.exchange;
			await Away.check();
			Waiting.sendSoon();
		});
		// The tab begins anew for whoever is here now, who sees nothing of it.
		await expect( owner.locator( "#bar-name" ) ).toHaveText( "Blake" , { timeout: 20_000 } );
		await owner.waitForTimeout( 5000 );
		expect( await states() ).toEqual( [] );
		expect( await tab.evaluate( () => Waiting.count() ) ).toBe( 1 );
		await tab.close();
		await owner.goto( "about:blank" );
		await signIn( owner , await host.link() );
		await isOpen( owner );
		const back = await openApp( owner , host );
		await expect.poll( () => read( back , id ) , { timeout: 20_000 } ).toBe( "Written while away" );
	});
});
