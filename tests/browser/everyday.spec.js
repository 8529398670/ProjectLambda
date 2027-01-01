// What the owner and the admins do every day: announcements, maintenance, letting in whoever asks,
// reports of problems, and how much the apps are used.
import { expect , frameOf , fromMenu , test } from "./fixtures.js";
import { checkOf , LONG , SIZES } from "./fits.js";
import { listed , make , openApp , read , run , settle , together } from "./share.js";

// Everybody on the host sees what it announces.
test.use( { isAlone: "everyday" } );

const body = ( page ) => page.locator( "#manage-body" );
const button = ( page , name ) => body( page ).getByRole( "button" , { name , exact: true } );
const notices = ( page ) => page.locator( "#notices" );
const send = ( page , verb , input = {} ) => page.evaluate( ( [ verb , input ] ) => Transport.send( verb , input ) , [ verb , input ] );
const inMinutes = ( count ) => new Date( Date.now() + count * 60_000 ).toISOString();
const look = ( page ) => page.evaluate( () => Bell.ask() );
const home = ( page ) => page.evaluate( async () => ( await Transport.send( "members.places" ) ).items[ 0 ].id );
const visit = ( page , host , path ) => page.goto( `${host.address}${path}` );

test.afterEach( async ( { owner } ) => {
	await send( owner , "maintenance.end" );
	for ( const { id } of ( await send( owner , "notes.list" ) ).items ) await send( owner , "notes.remove" , { id } );
});

test( "an announcement is there for everybody until they close it" , async ( { owner , browser , host } ) => {
	await together( { owner , browser , host } , "Alex" , async ( { page } ) => {
		await visit( owner , host , "/_host/notes" );
		await button( owner , "Make an announcement" ).click();
		await body( owner ).getByLabel( "What it says" ).fill( "The <b>printer</b> is back" );
		await button( owner , "Save" ).click();
		await expect( body( owner ).locator( ".shell-row" ) ).toContainText( "The <b>printer</b> is back" );
		// It comes over the open stream of the page, over which the person sees it at once.
		await expect( notices( page ) ).toContainText( "The <b>printer</b> is back" );
		await notices( page ).getByRole( "button" , { name: "Close" } ).click();
		await expect( notices( page ) ).toBeHidden();
		await page.reload();
		await frameOf( page );
		await look( page );
		await expect( notices( page ) ).toBeHidden();

		// Another text is news for whoever closed it.
		await button( owner , "Change" ).click();
		await body( owner ).getByLabel( "What it says" ).fill( "The printer is gone again" );
		await button( owner , "Save" ).click();
		await expect( notices( page ) ).toContainText( "gone again" );
		await expect( notices( owner ) ).toContainText( "gone again" );

		// An instance has its own, which say where they are from.
		await visit( owner , host , "/_host/people" );
		await button( owner , "Announcements" ).click();
		await button( owner , "Make an announcement" ).click();
		await body( owner ).getByLabel( "What it says" ).fill( "Only here" );
		await button( owner , "Save" ).click();
		await expect( notices( page ) ).toContainText( "Home: Only here" );
		const instance = await home( owner );
		const { items } = await send( owner , "notes.list" , { instance } );
		await send( owner , "notes.remove" , { id: items[ 0 ].id , instance } );
		await expect( notices( page ) ).not.toContainText( "Only here" );
	});
});

test( "what is changed during maintenance arrives afterwards" , async ( { owner , browser , host } ) => {
	await together( { owner , browser , host } , "Blake" , async ( { page , mine , theirs } ) => {
		expect( await make( theirs , "before" ) ).toBe( "" );
		await send( owner , "maintenance.plan" , { mode: "read_only" , starts: inMinutes( 60 * 24 ) , ends: inMinutes( 60 * 25 ) } );
		await expect( notices( page ) ).toContainText( "You can read everything then" );
		await send( owner , "maintenance.plan" , { mode: "read_only" , starts: inMinutes( 10 ) , ends: inMinutes( 30 ) } );
		await expect( notices( page ) ).toContainText( "begins soon" );

		// This browser hears of it only when it saves something.
		await page.evaluate( () => { Bell.ask = async () => {}; } );
		await send( owner , "maintenance.plan" , { mode: "read_only" , ends: inMinutes( 30 ) } );
		const set = ( frame , id , title ) => run( frame , ( id , title ) => host.docs.set( "cards" , id , { title } ).then( ( { waiting = false } ) => waiting ) , id , title );
		expect( await set( theirs , "before" , "meanwhile" ) ).toBe( true );
		expect( await make( theirs , "during" ) ).toBe( "" );
		expect( await read( theirs , "before" ) ).toBe( "meanwhile" );
		expect( await listed( theirs ) ).toEqual( [ "before" , "during" ] );
		await expect( page.locator( "#waiting-line" ) ).toHaveText( "Kept here until the maintenance is over: 2" );
		// The owner goes on, and the line says so.
		expect( await make( mine , "own" ) ).toBe( "" );
		await expect( notices( owner ) ).toContainText( "you can do everything" );

		// What cannot wait says why it is not saved.
		await page.reload();
		const again = await frameOf( page );
		await expect( notices( page ) ).toContainText( "Maintenance until" );
		await expect( page.locator( "#waiting-line" ) ).toBeVisible();
		expect( await read( again , "before" ) ).toBe( "meanwhile" );
		expect( await run( again , () => host.docs.purge( "cards" , "before" ) ) ).toBe( "read_only_now" );

		// It goes on over a restart of the host.
		await host.halt();
		await host.relaunch();
		await expect.poll( () => page.evaluate( () => Away.isAway ) ).toBe( false );
		expect( await page.evaluate( () => Waiting.due().length ) ).toBe( 2 );

		await send( owner , "maintenance.end" );
		await expect( page.locator( "#waiting-line" ) ).toBeHidden( { timeout: 20_000 } );
		await expect( notices( page ) ).toBeHidden();
		await page.reload();
		const after = await frameOf( page );
		expect( await listed( after ) ).toEqual( [ "before" , "during" ] );
		expect( await read( after , "before" ) ).toBe( "meanwhile" );
		expect( await page.evaluate( () => Waiting.all().length ) ).toBe( 0 );
	});
});

test( "a closed host shows its notice, and opens again by itself" , async ( { owner , browser , host } ) => {
	await together( { owner , browser , host } , "Casey" , async ( { page } ) => {
		const closed = page.locator( "#screen-closed" );
		await send( owner , "maintenance.plan" , { mode: "closed" , ends: inMinutes( 30 ) } );
		await expect( closed ).toBeVisible();
		await expect( closed ).toContainText( "The host opens again by itself" );
		for ( const path of [ "/" , "/test" , "/_host/account" ] ) {
			await visit( page , host , path );
			await expect( closed ).toBeVisible();
			await expect( page.locator( "#bar" ) ).toBeHidden();
		}
		await visit( owner , host , "/test" );
		expect( await make( await frameOf( owner ) , `closed-${Date.now()}` ) ).toBe( "" );

		await visit( page , host , "/test" );
		await expect( closed ).toBeVisible();
		await send( owner , "maintenance.end" );
		await look( page );
		await expect( closed ).toBeHidden();
		await frameOf( page );
	});
});

test( "whoever asks for an app is let in with one press" , async ( { owner , browser , host } ) => {
	await together( { owner , browser , host } , "Drew" , async ( { page , other } ) => {
		const instance = await home( owner );
		const app = await owner.evaluate( () => Page.current.app.id );
		await send( owner , "app_rights.save" , { instance , app , is_limited: false , people: [] , groups: [] , off: [ other ] } );
		const ask = async ( path , message ) => {
			await visit( page , host , path );
			const place = page.locator( "#nothing-ask" );
			await place.getByLabel( "A few words, if you like" ).fill( message );
			await expect( place ).toContainText( "Your name is sent along." );
			await place.getByRole( "button" , { name: "Ask for access" } ).click();
			await expect( place ).toHaveText( "It is sent. If somebody lets you in, you get a notification." );
		};
		// What is not there looks the same, and nobody hears of it.
		await ask( "/no-such-app" , "Please" );
		await ask( "/test" , "I need it for the party" );
		await expect.poll( async () => ( await send( owner , "asking.list" ) ).items.length , { timeout: 20_000 } ).toBe( 1 );

		await visit( owner , host , "/_host/attention" );
		const row = body( owner ).locator( ".shell-row" , { hasText: "Drew wants to open Test" } );
		await expect( row ).toContainText( "I need it for the party" );
		await expect( owner.locator( "#bar-count" ) ).toHaveText( /^[1-9]/ );
		await row.getByRole( "button" , { name: "Let them in" } ).click();
		await expect( owner.locator( "#manage-said" ) ).toContainText( "Drew can open it now." );
		await expect( row ).toBeHidden();
		await visit( page , host , "/_host/notices" );
		await body( page ).locator( "button.shell-row" ).first().click();
		await frameOf( page );
	});
});

test( "a doc that is not shared can be asked for where it would be" , async ( { owner , browser , host } ) => {
	await together( { owner , browser , host } , "Ellis" , async ( { page , mine } ) => {
		expect( await make( mine , "secret-plan" ) ).toBe( "" );
		await visit( page , host , "/test/card/secret-plan" );
		const theirs = await frameOf( page );
		// Another doc than the one in the address is none of this.
		expect( await read( theirs , "something" ) ).toBe( "not_found" );
		await expect( notices( page ) ).toBeHidden();
		expect( await read( theirs , "secret-plan" ) ).toBe( "not_found" );
		await notices( page ).getByRole( "button" , { name: "Ask for access" } ).click();
		const panel = page.locator( "#panel" );
		await panel.getByRole( "button" , { name: "Ask for access" } ).click();
		await expect( panel ).toContainText( "It is sent." );
		await expect.poll( async () => ( await send( owner , "asking.list" ) ).items.length , { timeout: 20_000 } ).toBe( 1 );

		await visit( owner , host , "/_host/attention" );
		const row = body( owner ).locator( ".shell-row" , { hasText: "Ellis wants to see something in Test" } );
		await row.getByRole( "button" , { name: "Open and share it" } ).click();
		await expect( owner.locator( "#sharing-heading" ) ).toBeVisible();
		expect( new URL( owner.url() ).pathname ).toBe( "/test/card/secret-plan" );
		await owner.evaluate( () => SharingPanel.close() );
		await visit( owner , host , "/_host/attention" );
		await row.getByRole( "button" , { name: "Take it off the list" } ).click();
		await expect( row ).toBeHidden();
	});
});

test( "a report says all that it sends, and nothing of a doc" , async ( { owner , browser , host } ) => {
	await together( { owner , browser , host } , "Finley" , async ( { page } ) => {
		await visit( page , host , "/test/card/private-name" );
		const theirs = await frameOf( page );
		expect( await read( theirs , "private-name" ) ).toBe( "not_found" );
		await fromMenu( page , "#bar-report" );
		const panel = page.locator( "#panel" );
		await expect( panel.locator( ".shell-log" ) ).toContainText( "App: Test" );
		await expect( panel.locator( ".shell-log" ) ).toContainText( "test/lambdas/" );
		await expect( panel ).toContainText( "The host cannot read what is in this app." );
		await expect( panel ).not.toContainText( "private-name" );
		await panel.getByLabel( "What went wrong" ).fill( "The list stays empty" );
		const picture = await page.evaluate( async () => {
			const canvas = Object.assign( document.createElement( "canvas" ) , { width: 3000 , height: 1500 } );
			canvas.getContext( "2d" ).fillRect( 0 , 0 , 1500 , 1500 );
			return canvas.toDataURL( "image/png" ).split( "," )[ 1 ];
		});
		await panel.getByLabel( "A picture, if it helps" ).setInputFiles( { name: "where-i-live.png" , mimeType: "image/png" , buffer: Buffer.from( picture , "base64" ) } );
		await expect( panel.locator( "img" ) ).toBeVisible();
		await panel.getByRole( "button" , { name: "Send" } ).click();
		await expect( page.locator( "#manage-said" ) ).toContainText( "The report is sent." );

		const [ sent ] = ( await send( owner , "reports.list" ) ).items;
		expect( JSON.stringify( sent ) ).not.toMatch( /private-name|where-i-live/ );
		expect( sent ).toMatchObject( { app: "Test" , link: `${host.address}/test` , has_picture: true } );
		await visit( owner , host , "/_host/reports" );
		await body( owner ).locator( "button.shell-row" , { hasText: "The list stays empty" } ).click();
		const image = body( owner ).locator( "img" );
		await expect.poll( () => image.evaluate( ( { naturalWidth } ) => naturalWidth ) ).toBe( 1600 );
		await body( owner ).getByLabel( "What you tell Finley" ).fill( "It is fixed" );
		await button( owner , "Close the report" ).click();
		await expect( owner.locator( "#manage-said" ) ).toContainText( "The report is closed." );
		await expect.poll( async () => JSON.stringify( ( await send( page , "notices.list" ) ).items ) ).toContain( "It is fixed" );

		// A page can open the same.
		const opened = run( theirs , () => host.report().then( () => "closed" ) );
		await expect( panel ).toBeVisible();
		await panel.getByRole( "button" , { name: "Close" } ).click();
		expect( await opened ).toBe( "closed" );
	});
});

test( "an error that the shell shows can be reported, and found again" , async ( { owner , host } ) => {
	await visit( owner , host , "/_host/people" );
	await body( owner ).locator( ".card" ).first().waitFor();
	const failed = await owner.evaluate( async () => {
		try { await Transport.send( "instances.rename" , { id: PeopleList.instance , name: "" } ); } catch ( error ) { Screen.explain( error ); }
		return Reports.errors.at( -1 );
	});
	await owner.locator( "#problem + .shell-report" ).click();
	const panel = owner.locator( "#panel" );
	await expect( panel.locator( ".shell-log" ) ).toContainText( failed );
	await panel.getByLabel( "What went wrong" ).fill( "A name cannot be empty?" );
	await panel.getByRole( "button" , { name: "Send" } ).click();
	await visit( owner , host , "/_host/reports" );
	await body( owner ).locator( "button.shell-row" , { hasText: "A name cannot be empty?" } ).click();
	await button( owner , "Find it" ).last().click();
	await expect( body( owner ).getByLabel( "Request" ) ).toHaveValue( failed.split( " " )[ 1 ] );
});

test( "how much the apps are used, and what failed" , async ( { owner , browser , host } ) => {
	await together( { owner , browser , host } , "Gray" , async ( { theirs } ) => {
		await run( theirs , () => host.call( "counter" , { fail: "yes" } ) );
		await visit( owner , host , "/_host/people" );
		await button( owner , "App usage" ).click();
		const card = body( owner ).locator( ".card" , { hasText: "People who opened it" } ).filter( { hasText: "Gray" } );
		await expect( card.first() ).toContainText( "From its pages:" );
		await visit( owner , host , "/_host/people" );
		await button( owner , "Errors" ).click();
		await expect( owner.locator( "#manage-heading" ) ).toHaveText( "Errors in Home" );
		await visit( owner , host , "/_host/apps" );
		await body( owner ).locator( "button.shell-row" , { hasText: "Test" } ).first().click();
		await expect( body( owner ) ).toContainText( "App usage" );
	});
});

test( "the links of an app are on its tile" , async ( { owner , host } ) => {
	await owner.evaluate( async () => {
		const { items } = await Transport.send( "apps.all" );
		const { id , text } = items.find( ( { slug } ) => slug === "test" );
		const { problems } = await Transport.send( "apps.save" , { id , base: text , text: `${text.trim()}\nlinks: {Repo: "https://example.com/repo", Notes: /notes}\noffline: read\n` } );
		if ( problems.length > 0 ) throw new Error( problems[ 0 ].message );
	});
	await visit( owner , host , "/" );
	const links = owner.locator( ".shell-app-box" , { hasText: "Test" } );
	await expect( links.getByRole( "link" , { name: "Repo" } ) ).toHaveAttribute( "href" , "https://example.com/repo" );
	await expect( links.getByRole( "link" , { name: "Repo" } ) ).toHaveAttribute( "rel" , "noopener noreferrer" );
	await openApp( owner , host );
	expect( await owner.evaluate( () => Page.current.collections.find( ( { name } ) => name === "cards" ).offline ) ).toBe( "read" );
	await visit( owner , host , "/" );
	await links.getByRole( "link" , { name: "Notes" } ).click();
	await expect( owner ).toHaveURL( `${host.address}/notes` );
	await owner.evaluate( async () => {
		const { items } = await Transport.send( "apps.all" );
		const { id , text } = items.find( ( { slug } ) => slug === "test" );
		await Transport.send( "apps.save" , { id , base: text , text: text.replace( /links: .*\noffline: .*\n/ , "" ) } );
	});
});

for ( const [ name , { width , height , touch } ] of Object.entries( SIZES ) ) {
	test.describe( name , () => {
		test.use( { viewport: { width , height } , hasTouch: touch } );

		test( `everything of this fits on ${name}` , async ( { owner , browser , host } , info ) => {
			test.slow();
			await settle( owner , "cards" , "new_docs: {encryption: end-to-end}" );
			const check = checkOf( owner , info , touch , { scrolls: "#notices" } );
			await send( owner , "notes.save" , { id: crypto.randomUUID() , text: `${LONG} ${"The printer is out of order. ".repeat( 15 )}` , tells: false } );
			await send( owner , "maintenance.plan" , { mode: "read_only" , starts: inMinutes( 60 ) , ends: inMinutes( 120 ) } );
			await visit( owner , host , "/" );
			await expect( notices( owner ) ).toContainText( "Maintenance from" );
			await check( "home" );
			await openApp( owner , host );
			await check( "app" );
			await fromMenu( owner , "#bar-report" );
			await owner.locator( "#panel .shell-log" ).waitFor();
			await check( "report" );
			await owner.locator( "#panel [data-close]" ).click();
			await visit( owner , host , "/_host/notes" );
			await button( owner , "Make an announcement" ).waitFor();
			await check( "notes" );
			await button( owner , "Make an announcement" ).click();
			await body( owner ).getByLabel( "What it says" ).waitFor();
			await check( "note" );
			await visit( owner , host , "/no-such-app" );
			await owner.locator( "#nothing-ask form" ).waitFor();
			await check( "nothing" );
			await send( owner , "reports.send" , { instance: await home( owner ) , message: `${LONG} does not work` , link: host.address , browser: "A browser" , versions: [ `test ${LONG}` ] , errors: [ `not_found ${crypto.randomUUID()}` ] } );
			await visit( owner , host , "/_host/reports" );
			await body( owner ).locator( "button.shell-row" ).first().waitFor();
			await check( "reports" );
			await body( owner ).locator( "button.shell-row" , { hasText: LONG } ).first().click();
			await button( owner , "Find it" ).first().waitFor();
			await check( "one-report" );
			await visit( owner , host , "/_host/people" );
			await button( owner , "App usage" ).click();
			await body( owner ).getByText( "People who opened it" ).first().waitFor();
			await check( "usage" );
			await visit( owner , host , "/_host/people" );
			await button( owner , "Errors" ).click();
			await expect( owner.locator( "#manage-heading" ) ).toHaveText( "Errors in Home" );
			await check( "errors" );
			await owner.evaluate( () => {
				Maintenance.found = { ...Maintenance.found , stage: "on" , mode: "closed" , passes: false };
				Maintenance.show();
			});
			await check( "closed" );
		});
	});
}
