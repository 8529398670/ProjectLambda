// The settings screens, and what a page asks the shell to show.
import { readFile } from "node:fs/promises";
import { breakCalls , callsOf , expect , frameOf , fromMenu , isOpen , mendCalls , test } from "./fixtures.js";

const body = ( page ) => page.locator( "#manage-body" );
const button = ( page , name ) => body( page ).getByRole( "button" , { name , exact: true } );
const tab = ( owner , name ) => body( owner ).getByRole( "tab" , { name , exact: true } );
const row = ( page , name ) => body( page ).locator( "button.shell-row" , { hasText: name } );

async function sure( page , name ) {
	await button( page , name ).click();
	await button( page , "Press again" ).click();
}

test( "an app is changed in a form and as text" , async ( { owner } ) => {
	await fromMenu( owner , "#bar-manage" );
	await row( owner , "/notes" ).click();
	const name = body( owner ).getByLabel( "Name" , { exact: true } );
	const before = await name.inputValue();
	await name.fill( "Notes: all of them" );
	await owner.getByLabel( "Show it on Home" ).uncheck();
	await tab( owner , "Text" ).click();
	const text = body( owner ).locator( "textarea" );
	await expect( text ).toHaveValue( /name: "Notes: all of them"/ );
	await expect( text ).toHaveValue( /listed: false/ );
	await text.fill( ( await text.inputValue() ) + "description: From the text\noffline: 1\n" );
	await button( owner , "Save" ).click();
	await expect( body( owner ).locator( ".alert-danger" ) ).toContainText( "offline must be edit, read or off" );
	await text.fill( ( await text.inputValue() ).replace( "offline: 1\n" , "" ) );
	await tab( owner , "Form" ).click();
	await expect( owner.getByLabel( "Description" ) ).toHaveValue( "From the text" );
	await button( owner , "Save" ).click();
	await expect( owner.locator( "#manage-said" ) ).toHaveText( "Saved." );
	await row( owner , "Notes: all of them" ).click();
	await button( owner , "Go back to the version before" ).click();
	await expect( row( owner , "/notes" ) ).toContainText( before );
	await expect( row( owner , "Notes: all of them" ) ).toHaveCount( 0 );
});

test( "an app is added and removed" , async ( { owner } ) => {
	await owner.goto( "/_host/apps" );
	await button( owner , "Add an app" ).click();
	await body( owner ).getByLabel( "Name" , { exact: true } ).fill( "Second" );
	await button( owner , "Save" ).click();
	await expect( body( owner ).locator( ".alert-danger" ) ).toContainText( "pages" );
	await body( owner ).getByLabel( "Page" , { exact: true } ).selectOption( "test/pages/start" );
	await button( owner , "Add" ).click();
	await owner.getByLabel( "Home" , { exact: true } ).check();
	await button( owner , "Save" ).click();
	await expect( row( owner , "Second" ) ).toBeVisible();
	await owner.goto( "/second" );
	await frameOf( owner );
	await owner.goto( "/_host/apps" );
	await row( owner , "Second" ).click();
	await sure( owner , "Remove" );
	await expect( owner.locator( "#manage-said" ) ).toHaveText( "The app is in the trash." );
	await expect( row( owner , "Second" ) ).toHaveCount( 0 );
	// It comes back as it was.
	await owner.goto( "/_host/trash" );
	await body( owner ).locator( "div.shell-row" , { hasText: "Second" } ).getByRole( "button" , { name: "Put back" } ).click();
	await expect( owner.locator( "#manage-said" ) ).toHaveText( "It is back." );
	await owner.goto( "/second" );
	await frameOf( owner );
	await owner.goto( "/_host/apps" );
	await row( owner , "Second" ).click();
	await sure( owner , "Remove" );
	await expect( owner.locator( "#manage-said" ) ).toHaveText( "The app is in the trash." );
	await owner.goto( "/_host/trash" );
	await body( owner ).locator( "div.shell-row" , { hasText: "Second" } ).getByRole( "button" , { name: "Delete for good" } ).click();
	await body( owner ).locator( "div.shell-row" , { hasText: "Second" } ).getByRole( "button" , { name: "Press again" } ).click();
	await expect( body( owner ).locator( "div.shell-row" , { hasText: "Second" } ) ).toHaveCount( 0 );
});

test( "a collection is made, allowed and removed" , async ( { owner } ) => {
	await isOpen( owner );
	await owner.goto( "/_host/collections" );
	await button( owner , "Add a collection" ).click();
	await body( owner ).getByLabel( "Name" , { exact: true } ).fill( "spare" );
	await owner.getByLabel( "New docs" ).selectOption( "host-readable" );
	await owner.getByLabel( "Fields to find and sort by" ).fill( "title\nsize" );
	await button( owner , "Save" ).click();
	await row( owner , "spare" ).click();
	await expect( body( owner ) ).toContainText( "0 docs" );
	await expect( body( owner ) ).toContainText( "You did not allow" );
	await button( owner , "Allow" ).click();
	await row( owner , "spare" ).click();
	await expect( body( owner ) ).toContainText( "You allowed the host" );
	await button( owner , "Take that back" ).click();
	await row( owner , "spare" ).click();
	await expect( body( owner ) ).toContainText( "You did not allow" );
	await expect( owner.getByLabel( "Fields to find and sort by" ) ).toHaveValue( "title\nsize" );
	await sure( owner , "Remove" );
	await expect( row( owner , "spare" ) ).toHaveCount( 0 );
	// One that a page uses stays.
	await row( owner , "cards" ).click();
	await sure( owner , "Remove" );
	await expect( owner.locator( "#problem" ) ).toContainText( "still use it" );
});

test( "a collection that only lambdas write is made, and given back" , async ( { owner } ) => {
	await owner.goto( "/_host/collections" );
	await button( owner , "Add a collection" ).click();
	await body( owner ).getByLabel( "Name" , { exact: true } ).fill( "tables" );
	await owner.getByLabel( "New docs" ).selectOption( "host-readable" );
	await owner.getByLabel( "Only these lambdas can change docs here" ).fill( "test/lambdas/docs" );
	await button( owner , "Save" ).click();
	await row( owner , "tables" ).click();
	await expect( owner.getByLabel( "Only these lambdas can change docs here" ) ).toHaveValue( "test/lambdas/docs" );
	// Nobody has to allow what belongs to no person.
	await expect( button( owner , "Allow" ) ).toHaveCount( 0 );
	await owner.getByLabel( "Only these lambdas can change docs here" ).fill( "" );
	await button( owner , "Save" ).click();
	await row( owner , "tables" ).click();
	await expect( owner.getByLabel( "Only these lambdas can change docs here" ) ).toHaveValue( "" );
	await sure( owner , "Remove" );
	await expect( row( owner , "tables" ) ).toHaveCount( 0 );
});

test( "repos, versions, and a token that stays hidden" , async ( { owner } ) => {
	await owner.goto( "/_host/repos" );
	await row( owner , "test/lambdas/echo" ).click();
	await expect( body( owner ) ).toContainText( "Versions" );
	await expect( body( owner ).locator( ".shell-rows" ) ).toContainText( "Live." );
	await owner.goBack();
	await expect( row( owner , "test/lambdas/echo" ) ).toBeVisible();
	await button( owner , "Look for new commits" ).click();
	await expect( owner.locator( "#manage-said" ) ).toHaveText( "Everything is up to date." );
	const calls = await callsOf( owner );
	await owner.evaluate( () => Manage.enter( () => RepoList.settings( { name: "none" , address: "https://example.com/a" , has_token: true , has_webhook_secret: false , check_every: 300 , hook: "" } ) ) );
	const token = owner.getByLabel( "Token" );
	expect( [ await token.getAttribute( "type" ) , await token.inputValue() , await token.getAttribute( "placeholder" ) ] ).toEqual( [ "password" , "" , "••••••••••••" ] );
	await button( owner , "Save" ).click();
	await expect( owner.locator( "#problem" ) ).toContainText( "no such repo" );
	// What nobody changed is not sent.
	expect( calls.filter( ( { verb } ) => verb.startsWith( "repos." ) ).map( ( { verb , input } ) => [ verb , input ] ) ).toEqual( [ [ "repos.change" , { name: "none" } ] ] );
});

test( "logs, times and what the host uses" , async ( { owner } ) => {
	await owner.goto( "/test" );
	const frame = await frameOf( owner );
	await frame.evaluate( () => host.log( "warn" , "A very special line" , { a: 1 } ) );
	await frame.evaluate( () => host.call( "lambdas/echo" , { a: 1 } ) );
	await owner.goto( "/_host/logs" );
	await owner.getByLabel( "Has the words" ).fill( "SPECIAL" );
	await button( owner , "Search" ).click();
	const line = body( owner ).locator( ".shell-line" );
	await expect( line ).toHaveCount( 1 );
	await expect( line ).toContainText( "test/pages/start" );
	await button( owner , "All of this request" ).click();
	await expect( owner.getByLabel( "Request ID" ) ).toHaveValue( /^[0-9a-f-]{36}$/ );
	await expect( line ).toHaveCount( 1 );
	await tab( owner , "Times of lambdas" ).click();
	await expect( body( owner ).locator( ".card" , { hasText: "test/lambdas/echo" } ) ).toContainText( "Half of the calls" );
	await tab( owner , "Lines" ).click();
	await owner.goto( "/_host/usage" );
	for ( const text of [ "left of the" , "Logs" , "Checks of new versions" , "docker/run.sh" ] ) await expect( body( owner ) ).toContainText( text );
	await owner.locator( "#manage-nav a" , { hasText: "Jobs" } ).click();
	await expect( owner.locator( "#manage-heading" ) ).toHaveText( "Jobs and schedules" );
});

test( "a private job shows its result" , async ( { owner } ) => {
	await owner.goto( "/test" );
	const frame = await frameOf( owner );
	await frame.evaluate( async () => {
		const { id } = await host.docs.create( "cards" , { title: "Milk" } );
		const requests = [ { verb: "docs.get" , input: { collection: "cards" , id } } ];
		const job = await host.start( "lambdas/docs" , { requests } , { docs: [ { collection: "cards" , ids: [ id ] } ] } );
		await host.result( job );
	});
	await owner.goto( "/_host/account" );
	await owner.locator( "a" , { hasText: "Show my jobs" } ).click();
	const job = body( owner ).locator( ".shell-row" ).first();
	await expect( job ).toContainText( "Finished" );
	await job.getByRole( "button" , { name: "Result" } ).click();
	await expect( body( owner ).locator( "pre" ) ).toContainText( "Milk" );
	await owner.goBack();
	await job.getByRole( "button" , { name: "Log" } ).click();
	await expect( body( owner ).locator( "pre" ) ).toBeVisible();
});

test( "what needs the owner is a number that leads to it" , async ( { owner } ) => {
	await expect( owner.locator( "#bar-manage" ) ).not.toHaveAttribute( "hidden" );
	await owner.evaluate( () => {
		const { send } = Transport;
		Transport.send = async function ( verb , input ) {
			return verb === "attention.list" ? { items: [ { kind: "release" , name: "test/lambdas/echo" , reason: "it ended with exit code 7" } ] } : send.call( this , verb , input );
		};
		return Attention.look( true );
	});
	await expect( owner.locator( "#bar-count" ) ).toHaveText( "1" );
	await fromMenu( owner , "#bar-attention" );
	await expect( body( owner ) ).toContainText( "It ended with exit code 7." );
	await body( owner ).getByRole( "button" , { name: "Open" } ).click();
	await expect( owner ).toHaveURL( "/_host/repos" );
});

test( "dialogs have the name of the app" , async ( { owner } ) => {
	await owner.goto( "/test" );
	const frame = await frameOf( owner );
	const [ heading , yes , no , field ] = [ "#ask-heading" , "#ask-yes" , "#ask-no" , "#ask-input" ].map( ( id ) => owner.locator( id ) );
	const ask = ( work , input ) => frame.evaluate( work , input );
	let answer = ask( () => host.say( "Hello\n<b>you</b>" , { heading: "My account" , app: "Lambda" } ) );
	await expect( heading ).toHaveText( "Test" );
	await expect( owner.locator( "#ask-text" ) ).toHaveText( "Hello\n<b>you</b>" );
	await expect( no ).toBeHidden();
	await yes.click();
	await answer;
	answer = ask( () => host.ask( "Sure?" , { yes: "Delete" } ) );
	await expect( yes ).toHaveText( "Delete" );
	await expect( heading ).toHaveText( "Test" );
	await no.click();
	expect( await answer ).toBe( false );
	answer = ask( () => host.askText( "Name" , { value: "Old" } ) );
	await expect( field ).toHaveValue( "Old" );
	await field.fill( "New" );
	await expect( yes ).toBeEnabled();
	await field.press( "Enter" );
	expect( await answer ).toBe( "New" );
	answer = ask( () => host.askText( "Name" ) );
	await expect( no ).toBeEnabled();
	await no.click();
	expect( await answer ).toBe( null );
	const codes = await ask( () => Promise.all( [ host.say( "a".repeat( 2001 ) ) , host.say() , host.ask( "a" , { yes: "a".repeat( 31 ) } ) ].map( ( one ) => one.catch( ( error ) => error.code ) ) ) );
	expect( codes ).toEqual( [ "bad_input" , "bad_input" , "bad_input" ] );

	// Those that wait go with the page.
	await ask( () => { for ( let count = 0; count < 3; count++ ) host.say( "Again" ).catch( () => {} ); } );
	await expect( owner.locator( "#ask" ) ).toBeVisible();
	await owner.evaluate( () => { history.pushState( null , "" , "/" ); return Shell.open(); } );
	await owner.locator( ".shell-app" ).first().waitFor();
	await expect( owner.locator( "#ask" ) ).toBeHidden();
});

test( "a page saves files" , async ( { owner } ) => {
	await owner.goto( "/test" );
	const frame = await frameOf( owner );
	// Nobody has pressed anything for a while, so the shell asks.
	await owner.evaluate( () => { Object.defineProperty( navigator , "userActivation" , { value: { isActive: false } , configurable: true } ); } );
	const saved = frame.evaluate( () => host.saveFile( new Blob( [ "one" ] , { type: "text/plain" } ) , "one.txt" ) );
	await expect( owner.locator( "#ask-text" ) ).toContainText( "one.txt" );
	const [ first ] = await Promise.all( [ owner.waitForEvent( "download" ) , owner.locator( "#ask-yes" ).click() ] );
	expect( [ first.suggestedFilename() , await readFile( await first.path() , "utf8" ) , await saved ] ).toEqual( [ "one.txt" , "one" , true ] );
	await owner.evaluate( () => { delete navigator.userActivation; } );
	await frame.evaluate( async () => {
		const { id } = await host.docs.create( "cards" , { title: "Paper" } );
		const file = await host.files.put( "cards" , id , new File( [ "two" ] , "two.txt" , { type: "text/plain" } ) );
		const button = document.createElement( "button" );
		button.id = "save-it";
		button.textContent = "Save it";
		button.addEventListener( "click" , async () => { button.dataset.saved = await host.saveFile( file.id ); } );
		document.body.prepend( button );
	});
	// The press on Save was one in the shell, so the one in the page has to come after its while.
	await owner.waitForFunction( () => !navigator.userActivation.isActive && !Press.isActive );
	const [ second ] = await Promise.all( [ owner.waitForEvent( "download" ) , frame.locator( "#save-it" ).click() ] );
	expect( [ second.suggestedFilename() , await readFile( await second.path() , "utf8" ) ] ).toEqual( [ "two.txt" , "two" ] );
	await expect( frame.locator( "#save-it" ) ).toHaveAttribute( "data-saved" , "true" );
	const wrong = await frame.evaluate( () => host.saveFile( new Blob( [ "" ] ) , "../a" ).catch( ( error ) => error.code ) );
	expect( wrong ).toBe( "bad_input" );
});

// isAsked says whether the browser would ask before the tab is closed.
const isAsked = ( page ) => page.evaluate( () => {
	const event = new Event( "beforeunload" , { cancelable: true } );
	dispatchEvent( event );
	return event.defaultPrevented;
});

test( "a change that did not reach the text is sent again, or nothing is saved" , async ( { owner } ) => {
	await fromMenu( owner , "#bar-manage" );
	await row( owner , "/notes" ).click();
	const field = owner.getByLabel( "Description" );
	const before = await field.inputValue();
	await breakCalls( owner , "apps.look" );
	await field.fill( "This text matters" );
	await field.press( "Tab" );
	await expect( owner.locator( "#problem" ) ).toContainText( "cannot be reached" );
	// The host still cannot be asked, so the form is not saved as if it were all there.
	await button( owner , "Save" ).click();
	await expect( owner.locator( "#problem" ) ).toContainText( "cannot be reached" );
	await expect( owner.locator( "#manage-said" ) ).toBeHidden();
	await expect( field ).toHaveValue( "This text matters" );
	await mendCalls( owner );
	await button( owner , "Save" ).click();
	await expect( owner.locator( "#manage-said" ) ).toHaveText( "Saved." );
	await row( owner , "/notes" ).click();
	await expect( owner.getByLabel( "Description" ) ).toHaveValue( "This text matters" );
	await owner.getByLabel( "Description" ).fill( before );
	await button( owner , "Save" ).click();
	await expect( owner.locator( "#manage-said" ) ).toHaveText( "Saved." );
});

test( "the changes of two fields that were lost go in the order they were made" , async ( { owner } ) => {
	await fromMenu( owner , "#bar-manage" );
	await row( owner , "/notes" ).click();
	const field = owner.getByLabel( "Description" );
	const before = await field.inputValue();
	await breakCalls( owner , "apps.look" );
	await field.fill( "first" );
	await field.press( "Tab" );
	await expect( owner.locator( "#problem" ) ).toContainText( "cannot be reached" );
	await field.fill( "second" );
	await field.press( "Tab" );
	await mendCalls( owner );
	// The form changes to the text and back, and shows what the text has.
	await tab( owner , "Text" ).click();
	await expect( body( owner ).locator( "textarea" ) ).toHaveValue( /description: second/ );
	await tab( owner , "Form" ).click();
	await expect( field ).toHaveValue( "second" );
	await field.fill( before );
	await field.press( "Tab" );
	await button( owner , "Save" ).click();
	await expect( owner.locator( "#manage-said" ) ).toHaveText( "Saved." );
});

test( "what is typed while the host reads the text is kept" , async ( { owner , host } ) => {
	await fromMenu( owner , "#bar-manage" );
	await row( owner , "/notes" ).click();
	await tab( owner , "Text" ).click();
	const text = body( owner ).locator( "textarea" );
	host.tunnel.delay = 1500;
	await text.focus();
	await owner.keyboard.press( "ControlOrMeta+End" );
	await owner.keyboard.type( "# one\n" );
	// Leaving the field sends the text to the host, which takes its time.
	await text.blur();
	await text.focus();
	await owner.keyboard.press( "ControlOrMeta+End" );
	await owner.keyboard.type( "# two" );
	host.tunnel.delay = 0;
	// Whatever the host reads, it is done when the editor has no more to read.
	await owner.evaluate( async () => { await Manage.draft.turn; } );
	await expect( text ).toHaveValue( /# one\n# two$/ );
	await text.blur();
	await owner.evaluate( async () => { await Manage.draft.turn; } );
	await expect( text ).toHaveValue( /# one\n# two\n?$/ );
});

test( "a form with changes that are not saved asks before it is left" , async ( { owner } ) => {
	await fromMenu( owner , "#bar-manage" );
	await row( owner , "/notes" ).click();
	const [ heading , stay , leave ] = [ "#ask-heading" , "#ask-no" , "#ask-yes" ].map( ( id ) => owner.locator( id ) );
	const field = owner.getByLabel( "Description" );
	const address = owner.url();

	// Nothing changed, so nothing is asked.
	await expect( field ).toBeVisible();
	await owner.goBack();
	await expect( row( owner , "/notes" ) ).toBeVisible();
	await expect( owner.locator( "#ask" ) ).toBeHidden();

	await row( owner , "/notes" ).click();
	await expect( field ).toBeVisible();
	await field.fill( "Not saved" );
	await field.press( "Tab" );
	await expect.poll( () => isAsked( owner ) ).toBe( true );

	// Back, and the answer is no: the form and the address are as they were.
	await owner.goBack();
	await expect( heading ).toHaveText( "Leave without saving?" );
	await stay.click();
	await expect( owner.locator( "#ask" ) ).toBeHidden();
	await expect( field ).toHaveValue( "Not saved" );
	await expect.poll( () => owner.url() ).toBe( address );
	expect( await owner.evaluate( () => history.state.form === Manage.entry ) ).toBe( true );

	// A link of the shell asks too.
	await owner.locator( "#manage-nav a" , { hasText: "Collections" } ).click();
	await expect( heading ).toHaveText( "Leave without saving?" );
	await stay.click();
	await expect( field ).toHaveValue( "Not saved" );
	await expect( owner ).toHaveURL( address );

	// The button in the form too, and yes leaves it and drops the changes.
	await button( owner , "Back" ).click();
	await expect( heading ).toHaveText( "Leave without saving?" );
	await leave.click();
	await expect( row( owner , "/notes" ) ).toBeVisible();
	await expect( owner.locator( "#ask" ) ).toBeHidden();
	expect( await isAsked( owner ) ).toBe( false );
	await row( owner , "/notes" ).click();
	await expect( owner.getByLabel( "Description" ) ).not.toHaveValue( "Not saved" );

	// A change in the text counts too, and so does one that is saved: that leaves without a question.
	await tab( owner , "Text" ).click();
	await body( owner ).locator( "textarea" ).fill( "name: Notes\n" );
	await expect.poll( () => isAsked( owner ) ).toBe( true );
	await owner.goBack();
	await expect( heading ).toHaveText( "Leave without saving?" );
	await leave.click();
	await expect( row( owner , "/notes" ) ).toBeVisible();
});

test( "a second tab that saves old settings is told what happened" , async ( { owner , context } ) => {
	await owner.goto( "/_host/apps" );
	const second = await context.newPage();
	await second.goto( "/_host/apps" );
	for ( const page of [ owner , second ] ) await row( page , "/notes" ).click();
	const before = await owner.getByLabel( "Description" ).inputValue();
	await owner.getByLabel( "Description" ).fill( "from one" );
	await button( owner , "Save" ).click();
	await expect( owner.locator( "#manage-said" ) ).toHaveText( "Saved." );
	await second.getByLabel( "Description" ).fill( "from two" );
	await button( second , "Save" ).click();
	await expect( second.locator( "#problem" ) ).toContainText( "These settings were changed somewhere else" );
	await expect( second.locator( "#problem" ) ).not.toContainText( "devices" );
	await expect( second.locator( "#problem" ) ).toContainText( "Open them again" );
	await expect( second.getByLabel( "Description" ) ).toHaveValue( "from two" );
	await second.close();
	await row( owner , "/notes" ).click();
	await owner.getByLabel( "Description" ).fill( before );
	await button( owner , "Save" ).click();
	await expect( owner.locator( "#manage-said" ) ).toHaveText( "Saved." );
});

test( "a long entry in the logs shows about 6 lines and a button for all of it" , async ( { owner } ) => {
	await owner.goto( "/test" );
	const frame = await frameOf( owner );
	await frame.evaluate( async () => {
		await host.log( "info" , "tall-entry\n" + "line\n".repeat( 299 ) );
		await host.log( "info" , "wide-entry " + "W".repeat( 3000 ) );
		await host.log( "info" , "short-entry" );
	});
	await owner.goto( "/_host/logs" );
	const entry = ( text ) => body( owner ).locator( ".shell-line" , { hasText: text } );
	const height = ( text ) => entry( text ).locator( ".shell-said" ).evaluate( ( said ) => said.clientHeight );
	const full = ( text ) => entry( text ).locator( ".shell-said" ).evaluate( ( said ) => said.scrollHeight );
	await expect( entry( "short-entry" ) ).toBeVisible();
	await expect( entry( "short-entry" ).getByRole( "button" , { name: "More" , exact: true } ) ).toHaveCount( 0 );
	for ( const name of [ "tall-entry" , "wide-entry" ] ) {
		const more = entry( name ).getByRole( "button" , { name: "More" , exact: true } );
		await expect( more ).toBeVisible();
		expect( ( await more.boundingBox() ).height ).toBeGreaterThanOrEqual( 44 );
		const lineHeight = await entry( name ).locator( ".shell-said" ).evaluate( ( said ) => parseFloat( getComputedStyle( said ).lineHeight ) );
		expect( await height( name ) ).toBeLessThanOrEqual( lineHeight * 6 + 2 );
		await more.click();
		const less = entry( name ).getByRole( "button" , { name: "Less" , exact: true } );
		await expect( less ).toBeVisible();
		expect( await height( name ) ).toBe( await full( name ) );
		expect( await height( name ) ).toBeGreaterThan( lineHeight * 20 );
		await less.click();
		await expect( more ).toBeVisible();
		expect( await height( name ) ).toBeLessThanOrEqual( lineHeight * 6 + 2 );
	}
	expect( await owner.evaluate( () => document.documentElement.scrollWidth - innerWidth ) ).toBeLessThanOrEqual( 0 );
});

test( "a change on these screens can be undone" , async ( { owner } ) => {
	const press = async ( direction ) => {
		await owner.locator( `#bar-${direction}` ).click();
		await owner.evaluate( () => Undo.turn );
	};
	await fromMenu( owner , "#bar-manage" );
	await row( owner , "/notes" ).click();
	await body( owner ).getByLabel( "Name" , { exact: true } ).fill( "Renamed" );
	await button( owner , "Save" ).click();
	await expect( row( owner , "Renamed" ) ).toBeVisible();
	await row( owner , "Renamed" ).click();
	await sure( owner , "Remove" );
	await expect( owner.locator( "#manage-said" ) ).toContainText( "in the trash" );
	await expect( row( owner , "/notes" ) ).toHaveCount( 0 );
	await press( "undo" );
	await expect( owner.locator( "#manage-said" ) ).toContainText( "Undone: Renamed" );
	await expect( row( owner , "Renamed" ) ).toBeVisible();
	await press( "undo" );
	await expect( row( owner , "/notes" ) ).not.toContainText( "Renamed" );
	await press( "redo" );
	await expect( row( owner , "Renamed" ) ).toBeVisible();
	await owner.locator( "#manage-said" ).getByRole( "button" , { name: "Undo" } ).click();
	await expect( row( owner , "/notes" ) ).not.toContainText( "Renamed" );

	// What is not saved is not lost for it.
	await row( owner , "/notes" ).click();
	await body( owner ).getByLabel( "Name" , { exact: true } ).fill( "Half" );
	await owner.locator( "#bar-redo" ).click();
	await owner.locator( "#ask-no" ).click();
	await expect( body( owner ).getByLabel( "Name" , { exact: true } ) ).toHaveValue( "Half" );
});
