// Links that are pasted, and going back from a screen that waits for something.
import { another , expect , invite , join , test } from "./fixtures.js";
test.use( { isAlone: "pasted_links" , signingIn: "{passwords: true}" } );
test.setTimeout( 60_000 );

// failOnce has the next request for a verb fail in the browser, before it is sent.
const failOnce = ( page , verb , error ) => page.evaluate( ( { verb , error } ) => {
	const { send } = Transport;
	let left = 1;
	Transport.send = async function( asked , ...more ) {
		if ( asked === verb && left-- > 0 ) throw new HostError( error.status , { source: "host" , message: "Said by the test." , ...error } );
		return send.call( this , asked , ...more );
	};
} , { verb , error } );
const CODE = { status: 401 , code: "second_needed" , details: { codes: true , passkey: false } };

async function paste( page , link ) {
	await page.locator( "#paste-link" ).fill( link );
	await page.locator( "#paste-form button" ).click();
}

test( "an invite pasted in My account of somebody else leaves nothing of them" , async ( { owner , browser , host } ) => {
	const [ first , second ] = [ await invite( owner , host ) , await invite( owner , host ) ];
	await another( browser , ( page ) => join( page , first , "Abe" ) );
	// It opens no docs, and so My account has a field for another link.
	const closed = await owner.evaluate( async () => {
		const { items: [ { instance } ] } = await Transport.send( "accounts.list" );
		const { items } = await Transport.send( "members.list" , { instance: instance.id } );
		const made = await Transport.send( "members.make_link" , { account: items.find( ( { name } ) => name === "Abe" ).id } );
		return SignIn.write( location.origin , made.link );
	});
	await another( browser , async ( page ) => {
		await page.goto( closed );
		await page.locator( "#sign-in-button" ).click();
		await page.locator( "#home-closed" ).waitFor();
		await page.goto( `${host.address}/_host/account` );
		await page.locator( "#paste-link" ).waitFor();
		await page.evaluate( () => { window.isOld = true; } );
		await paste( page , second );
		await page.locator( "#screen-join" ).waitFor();
		expect( await page.evaluate( () => [ window.isOld , location.hash ] ) ).toEqual( [ undefined , "" ] );
		await page.locator( "#join-name" ).fill( "Bea" );
		await page.locator( "#join-form button" ).click();
		await page.locator( "#screen-recovery" ).waitFor();
		await expect( page.locator( "#bar-name" ) ).not.toHaveText( "Abe" );
	});
});

test( "a computer that others use stays one when an invite is pasted" , async ( { owner , browser , host } ) => {
	const link = await invite( owner , host );
	await another( browser , async ( page ) => {
		await page.goto( host.address );
		await page.locator( "#screen-signed-out .shell-shared input" ).check();
		await paste( page , link );
		await page.locator( "#screen-join" ).waitFor();
		await expect( page.locator( "#screen-join .shell-shared input" ) ).toBeChecked();
		expect( await page.evaluate( () => Device.wantsShared ) ).toBe( true );
	});
});

test( "a PIN for a group link does not go along with the next invite" , async ( { owner , browser , host } ) => {
	const [ group , single ] = [ await invite( owner , host , "user" , { places: 5 } ) , await invite( owner , host ) ];
	await another( browser , async ( page ) => {
		await page.goto( host.address );
		await paste( page , group );
		await page.locator( "#join-name" ).fill( "Gil" );
		await page.locator( "#join-pin" ).fill( "482915" );
		await failOnce( page , "invites.join" , { status: 404 , code: "not_found" } );
		await page.locator( "#join-form button" ).click();
		await page.locator( "#screen-signed-out" ).waitFor();
		await paste( page , single );
		await page.locator( "#screen-join" ).waitFor();
		await page.locator( "#join-name" ).fill( "Gil" );
		await page.locator( "#join-form button" ).click();
		await page.locator( "#screen-recovery" ).waitFor();
	});
});

test( "a pasted link of another host does not keep a password from working" , async ( { browser , host } ) => {
	const good = await host.link();
	await another( browser , async ( page ) => {
		await page.goto( host.address );
		await paste( page , good.replace( /host=[^&]+/ , `host=${"A".repeat( 43 )}` ) );
		await expect( page.locator( "#problem" ) ).not.toBeEmpty();
		await page.locator( "#password-name" ).fill( "nobody" );
		await page.locator( "#password-value" ).fill( "four words in a row" );
		await page.locator( "#password-form button" ).click();
		await expect( page.locator( "#problem" ) ).toContainText( "does not go with" );
	});
});

test( "going back from the code screen leaves the button that led there" , async ( { owner , host } ) => {
	await owner.goto( host.address );
	await owner.locator( ".shell-app" ).first().waitFor();
	await owner.evaluate( () => Shell.visit( "/_host/account" ) );
	await owner.locator( "#screen-account" ).waitFor();
	await owner.context().clearCookies();
	await owner.evaluate( () => { Transport.forget(); return Shell.open(); } );
	await owner.locator( "#password-form" ).waitFor();
	await failOnce( owner , "passwords.sign_in" , CODE );
	await owner.locator( "#password-name" ).fill( "sam" );
	await owner.locator( "#password-value" ).fill( "four words in a row" );
	await owner.locator( "#password-form button" ).click();
	await owner.locator( "#code-value" ).waitFor();
	await owner.goBack();
	await owner.locator( "#password-form" ).waitFor();
	await expect( owner.locator( "#password-form button" ) ).toBeEnabled();
});

test( "Back returns to the question about a connected service" , async ( { owner , host } ) => {
	await owner.goto( `${host.address}/_host/services#connect=x&account=y&app=z` );
	await owner.locator( "#screen-manage" ).waitFor();
	await owner.locator( "#bar-home" ).click();
	await owner.locator( ".shell-app" ).first().waitFor();
	await owner.goBack();
	await expect( owner.locator( "#screen-manage" ) ).toBeVisible();
});

test( "whoever joined gets on when the connection drops right after" , async ( { owner , browser , host } ) => {
	const link = await invite( owner , host );
	await another( browser , async ( page ) => {
		await page.goto( link );
		await page.locator( "#join-name" ).fill( "Dot" );
		await page.evaluate( () => {
			Transport.restart = async () => { throw new HostError( 0 , { code: "unreachable" , message: "It was lost." , source: "browser" } ); };
		});
		await page.locator( "#join-form button" ).click();
		await expect( page.locator( "#bar-name" ) ).toHaveText( "Dot" );
		expect( new URL( page.url() ).pathname ).toBe( "/" );
	});
});
