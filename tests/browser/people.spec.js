// The screens for people: inviting, roles, end dates, who can open an app, limits, helping and
// removing, as the owner and as an admin.
import { another , expect , frameOf , fromMenu , isOpen , signIn , test } from "./fixtures.js";
import { answering , listed , make , read , run , share , together } from "./share.js";

// Its people are not those of the other files.
test.use( { isAlone: "people" } );

const body = ( page ) => page.locator( "#manage-body" );
const button = ( page , name ) => body( page ).getByRole( "button" , { name , exact: true } );
const row = ( page , name ) => body( page ).locator( "button.shell-row" , { hasText: name } );
const card = ( page , heading ) => body( page ).locator( ".card" , { has: page.getByRole( "heading" , { name: heading , exact: true } ) } );
const said = ( page ) => page.locator( "#manage-said" );
const day = ( from ) => new Date( Date.now() + from * 24 * 60 * 60 * 1000 ).toISOString().slice( 0 , 10 );

const save = ( frame , id ) => frame.evaluate( ( id ) => host.docs.create( "cards" , { title: id } , { id } ).then( ( doc ) => doc.id , ( { code } ) => code ) , id );

async function people( page , host ) {
	await page.goto( `${host.address}/_host/people` );
	await card( page , "Invites" ).waitFor();
}

async function sure( place , name ) {
	await place.getByRole( "button" , { name , exact: true } ).click();
	await place.getByRole( "button" , { name: "Press again" } ).click();
}

// invite goes through the screen and gives the link.
async function invite( page , host , fill = async () => {} ) {
	await people( page , host );
	await isOpen( page );
	await button( page , "Invite somebody" ).click();
	await fill( page );
	await button( page , "Make a link" ).click();
	await body( page ).locator( "canvas" ).waitFor();
	return body( page ).getByLabel( "Link" , { exact: true } ).inputValue();
}

async function join( page , link , name ) {
	await page.goto( link );
	await page.locator( "#join-name" ).waitFor();
	if ( name ) await page.locator( "#join-name" ).fill( name );
	await page.locator( "#join-form button" ).click();
	await page.locator( "#recovery-later" ).click();
	await page.locator( "#passkey-later" ).click();
	await page.locator( ".shell-app" ).first().waitFor();
	await isOpen( page );
}

async function open( page , host , name ) {
	await people( page , host );
	await row( page , name ).first().click();
	await expect( page.locator( "#manage-heading" ) ).toHaveText( name );
}

test( "somebody is invited, made an admin, and sees only what is theirs" , async ( { owner , browser , host } ) => {
	const link = await invite( owner , host , ( page ) => body( page ).getByLabel( "Their name" ).fill( "Alex" ) );
	await people( owner , host );
	await expect( row( owner , "Alex" ) ).toContainText( "User · by Sam" );
	await another( browser , async ( page ) => {
		await page.goto( link );
		await expect( page.locator( "#join-name" ) ).toHaveValue( "Alex" );
		await expect( page.locator( "#join-own" ) ).toBeHidden();
		await join( page , link );
		await page.locator( "#bar-menu" ).click();
		await expect( page.locator( "#bar-account" ) ).toBeVisible();
		await expect( page.locator( "#bar-manage" ) ).toBeHidden();
		await page.goto( `${host.address}/_host/people` );
		await expect( page.locator( "#screen-nothing" ) ).toBeVisible();

		await open( owner , host , "Alex" );
		await expect( body( owner ) ).toContainText( "Invited by Sam" );
		await card( owner , "Role" ).getByLabel( "Role" ).selectOption( { label: "Admin" } );
		await card( owner , "Role" ).getByRole( "button" ).click();
		await expect( said( owner ) ).toHaveText( "Saved." );
		await expect( row( owner , "Alex" ) ).toContainText( "Admin" );

		await page.goto( host.address );
		await fromMenu( page , "#bar-manage" );
		await card( page , "Invites" ).waitFor();
		await expect( page.locator( "#manage-nav" ) ).toBeHidden();
		// No limits and no fingerprint for an admin, and nothing to change about the owner.
		await expect( card( page , "Limits for everybody here" ) ).toHaveCount( 0 );
		await row( page , "Sam" ).click();
		await expect( card( page , "Storage" ) ).toBeVisible();
		await expect( button( page , "Remove from this instance" ) ).toHaveCount( 0 );
		await page.goto( `${host.address}/_host/apps` );
		await expect( page.locator( "#screen-nothing" ) ).toBeVisible();

		// What an admin makes brings in others too, with a role up to their own.
		const theirs = await invite( page , host , async () => {
			await expect( body( page ).getByLabel( "Role" ).locator( "option" ) ).toHaveText( [ "Admin" , "User" , "Viewer" ] );
			await body( page ).getByLabel( "Who is it for" ).selectOption( { label: "A group, with one link for all" } );
			await expect( body( page ).getByLabel( "Role" ).locator( "option" ) ).toHaveText( [ "User" , "Viewer" ] );
			await body( page ).getByLabel( "How many people can join" ).fill( "2" );
		});
		await another( browser , ( other ) => join( other , theirs , "Kim" ) );
		await people( page , host );
		await expect( row( page , "A group" ) ).toContainText( "1 of 2 joined" );
		await expect( row( page , "A group" ) ).toContainText( "Joined: Kim" );
		// A new link takes the place of the old one, for whoever is left.
		await row( page , "A group" ).click();
		await button( page , "Make a new link" ).click();
		await body( page ).locator( "canvas" ).waitFor();
		const next = await body( page ).getByLabel( "Link" , { exact: true } ).inputValue();
		await another( browser , async ( other ) => {
			await other.goto( theirs );
			await expect( other.locator( "body" ) ).toContainText( "This invite does not work any more" );
		});
		await people( page , host );
		await expect( row( page , "A group" ) ).toContainText( "0 of 1 joined" );
		await row( page , "A group" ).click();
		await body( page ).getByLabel( "From now on" ).selectOption( "30" );
		await button( page , "Set this end" ).click();
		await expect( said( page ) ).toHaveText( "Saved." );
		await row( page , "A group" ).click();
		await sure( body( page ) , "Cancel it" );
		await expect( said( page ) ).toHaveText( "The invite is cancelled." );
		await another( browser , async ( other ) => {
			await other.goto( next );
			await expect( other.locator( "body" ) ).toContainText( "This invite does not work any more" );
		});
	});
});

test( "whoever joins by a link for a group sees only what is theirs" , async ( { owner , browser , host } ) => {
	await owner.goto( `${host.address}/test` );
	expect( await make( await frameOf( owner ) , "of-sam" ) ).toBe( "" );
	const link = await invite( owner , host , async () => {
		await body( owner ).getByLabel( "Who is it for" ).selectOption( { label: "A group, with one link for all" } );
		await body( owner ).getByLabel( "How many people can join" ).fill( "2" );
	});
	await another( browser , ( first ) => another( browser , async ( second ) => {
		const frames = [];
		for ( const [ page , name ] of [ [ first , "Pat" ] , [ second , "Lou" ] ] ) {
			await join( page , link , name );
			await isOpen( page );
			await page.goto( `${host.address}/test` );
			frames.push( await frameOf( page ) );
			expect( await make( frames.at( -1 ) , `of-${name}` ) ).toBe( "" );
		}
		for ( const [ frame , name , other ] of [ [ frames[ 0 ] , "Pat" , "Lou" ] , [ frames[ 1 ] , "Lou" , "Pat" ] ] ) {
			expect( await listed( frame ) ).toEqual( [ `of-${name}` ] );
			for ( const id of [ "of-sam" , `of-${other}` ] ) expect( await read( frame , id ) ).toBe( "not_found" );
		}
	}));
});

test( "whoever is removed opens nothing that is written afterwards" , async ( { owner , browser , host } ) => {
	await together( { owner , browser , host } , "Uma" , async ( { page , mine , theirs , other } ) => {
		expect( await make( mine , "of-both" ) ).toBe( "" );
		await answering( owner , "yes" , () => share( mine , "of-both" , [ { account: other , can: "change" } ] ) );
		expect( await read( theirs , "of-both" ) ).toBe( "of-both" );
		await open( owner , host , "Uma" );
		await sure( body( owner ) , "Remove from this instance" );
		await owner.goto( `${host.address}/test` );
		const again = await frameOf( owner );
		expect( await run( again , () => host.docs.set( "cards" , "of-both" , { title: "later" } ).then( () => "" ) ) ).toBe( "" );
		expect( await read( again , "of-both" ) ).toBe( "later" );
		// The page that is open says so at its next request and has nothing of it. The page after
		// that knows nobody any more.
		const got = await read( theirs , "of-both" ).catch( () => "closed" );
		expect( got ).not.toBe( "later" );
		await expect( page.locator( "#screen-removed" ) ).toBeVisible();
		await page.goto( `${host.address}/test` );
		await expect( page.locator( "#screen-signed-out" ) ).toBeVisible();
	});
});

test( "an end date, a closed app and limits" , async ( { owner , browser , host } ) => {
	const link = await invite( owner , host );
	await another( browser , async ( page ) => {
		await join( page , link , "Lee" );
		const setEnd = async ( day ) => {
			await open( owner , host , "Lee" );
			await body( owner ).getByLabel( "Until" ).fill( day );
			await card( owner , "End date" ).getByRole( "button" ).click();
			await expect( said( owner ) ).toHaveText( "Saved." );
		};
		await setEnd( day( 4 ) );
		await owner.goto( `${host.address}/_host/attention` );
		await expect( body( owner ) ).toContainText( "The time of Lee ends on" );
		await body( owner ).locator( ".shell-row" , { hasText: "The time of Lee" } ).getByRole( "button" , { name: "Open" } ).click();
		await expect( owner.locator( "#manage-heading" ) ).toHaveText( "Lee" );
		await page.goto( `${host.address}/test` );
		await frameOf( page );
		await expect( page.locator( "#notices" ) ).toContainText( "Your time in Home ends on" );
		await page.locator( "#notices button" ).click();
		await expect( page.locator( "#notices" ) ).toBeHidden();

		await setEnd( day( -1 ) );
		await expect( row( owner , "Lee" ) ).toContainText( "Their time was over" );
		await page.goto( `${host.address}/test` );
		await expect( page.locator( "#problem" ) ).toContainText( "Your time here is over" );
		await page.goto( host.address );
		await expect( page.locator( "#notices" ) ).toContainText( "Nothing of yours is deleted" );
		await setEnd( "" );
		await page.goto( `${host.address}/test` );
		await frameOf( page );

		// Without the tick the app is gone for them.
		const app = card( owner , "Who can open the apps" ).locator( "button.shell-row" , { hasText: "Test" } ).first();
		const tick = async ( isOn ) => {
			await people( owner , host );
			await app.click();
			await body( owner ).getByLabel( "Lee" , { exact: true } ).setChecked( isOn );
			await button( owner , "Save" ).click();
			await expect( said( owner ) ).toHaveText( "Saved." );
		};
		await tick( false );
		await expect( app ).toContainText( "Everybody but 1" );
		await page.goto( `${host.address}/test` );
		await expect( page.locator( "#screen-nothing" ) ).toBeVisible();
		await tick( true );
		await expect( app ).toContainText( "Everybody" );
		await page.goto( `${host.address}/test` );
		await frameOf( page );

		const field = ( heading , name ) => card( owner , heading ).getByLabel( name );
		await field( "Limits for everybody here" , "Storage in GB" ).fill( "1.5" );
		const saved = owner.waitForResponse( ( answer ) => answer.request().method() === "POST" );
		await card( owner , "Limits for everybody here" ).getByRole( "button" ).click();
		await saved;
		await expect( card( owner , "Limits for everybody here" ).getByRole( "button" ) ).toBeEnabled();
		await expect( said( owner ) ).toHaveText( "Saved." );
		await open( owner , host , "Lee" );
		await expect( card( owner , "Storage" ) ).toContainText( "of 1.5 GB used" );
		await expect( field( "Limits" , "Storage in GB" ) ).toHaveAttribute( "placeholder" , "1.5" );
		await field( "Limits" , "Storage in GB" ).fill( "0.25" );
		await field( "Limits" , "Requests a minute" ).fill( "90" );
		await card( owner , "Limits" ).getByRole( "button" ).click();
		await expect( said( owner ) ).toHaveText( "Saved." );
		await open( owner , host , "Lee" );
		await expect( card( owner , "Storage" ) ).toContainText( "of 250 MB used" );
		await expect( field( "Limits" , "Requests a minute" ) ).toHaveValue( "90" );
	});
});

test( "somebody is helped to sign in, and then removed" , async ( { owner , browser , host } ) => {
	const link = await invite( owner , host );
	await another( browser , ( page ) => another( browser , async ( device ) => {
		await join( page , link , "Mo" );
		await page.goto( `${host.address}/test` );
		expect( await save( await frameOf( page ) , "of-mo" ) ).toBe( "of-mo" );

		await open( owner , host , "Mo" );
		await button( owner , "Make a sign-in link" ).click();
		await body( owner ).locator( "canvas" ).waitFor();
		await signIn( device , await body( owner ).getByLabel( "Link" , { exact: true } ).inputValue() );
		// It opens no docs, and every device says who made it until that is read.
		await expect( device.locator( "#home-closed" ) ).toBeVisible();
		await expect( device.locator( "#notices" ) ).toContainText( "Sam made a link that signs in as you" );
		await page.goto( `${host.address}/_host/account` );
		await expect( page.locator( "#notices" ) ).toContainText( "Sam made a link that signs in as you" );
		await page.locator( "#notices button" ).click();
		await expect( page.locator( "#notices" ) ).toBeHidden();
		await device.reload();
		await device.locator( ".shell-app" ).first().waitFor();
		await expect( device.locator( "#notices" ) ).toBeHidden();

		await open( owner , host , "Mo" );
		await expect( card( owner , "Their devices" ).locator( ".shell-row" ) ).toHaveCount( 2 );
		await sure( card( owner , "Their devices" ).locator( ".shell-row" ).first() , "Sign out" );
		await expect( card( owner , "Their devices" ).locator( ".shell-row" ) ).toHaveCount( 1 );

		await sure( body( owner ) , "Remove from this instance" );
		await expect( said( owner ) ).toContainText( "1 docs wait" );
		await page.goto( host.address );
		await expect( page.locator( "#screen-removed" ) ).toBeVisible();
		await owner.goto( `${host.address}/_host/attention` );
		await body( owner ).locator( ".shell-row" , { hasText: "Mo was removed" } ).getByRole( "button" , { name: "Open" } ).click();
		const left = card( owner , "What removed people left" );
		await expect( left ).toContainText( "1 of them only their own devices could read" );
		await expect( left.getByRole( "button" , { name: "Pass them on" } ) ).toHaveCount( 0 );
		await sure( left , "To the trash" );
		await expect( said( owner ) ).toHaveText( "Done." );
		await expect( left ).toHaveCount( 0 );
	}));
});

test( "somebody who is here already joins another instance with the same sign-in" , async ( { owner , browser , host } ) => {
	const link = await invite( owner , host );
	await another( browser , async ( page ) => {
		await join( page , link , "Jo" );
		await owner.goto( `${host.address}/_host/instances` );
		await button( owner , "Add an instance" ).click();
		await body( owner ).getByLabel( "Name" , { exact: true } ).fill( "Lab" );
		await body( owner ).getByLabel( "Settings to start with" ).selectOption( { label: "Home" } );
		await button( owner , "Add an instance" ).click();
		await row( owner , "Lab" ).click();
		await button( owner , "Show the people" ).click();
		await expect( body( owner ).getByLabel( "Instance" , { exact: true } ).locator( "option:checked" ) ).toHaveText( "Lab" );
		await button( owner , "Invite somebody" ).click();
		await button( owner , "Make a link" ).click();
		await body( owner ).locator( "canvas" ).waitFor();
		const lab = await body( owner ).getByLabel( "Link" , { exact: true } ).inputValue();
		await page.goto( lab );
		await expect( page.locator( "#join-heading" ) ).toHaveText( "Join Lab" );
		await page.getByRole( "button" , { name: "Join as Jo" } ).click();
		await page.locator( ".shell-app-accounts" ).first().waitFor();
		await isOpen( page );
		await page.locator( ".shell-app-box" , { hasText: "Test" } ).first().getByRole( "button" , { name: /Lab/ } ).click();
		expect( await save( await frameOf( page ) , "in-lab" ) ).toBe( "in-lab" );
		// Whoever is there already cannot come twice.
		await another( browser , async ( other ) => {
			await other.goto( lab );
			await expect( other.locator( "body" ) ).toContainText( "This invite does not work any more" );
		});
		await owner.goto( lab );
		await expect( owner.locator( "body" ) ).toContainText( "This invite does not work any more" );
		const again = await owner.evaluate( async () => {
			await Owner.open();
			const { items } = await Transport.send( "accounts.list" );
			return ( await Letting.invite( items.find( ( { instance } ) => instance.name === "Lab" ).id ) ).link;
		});
		await page.goto( again );
		await expect( page.locator( "#join-there" ) ).toHaveText( "Jo is in Lab already." );
		await expect( page.locator( "#join-own" ) ).toBeHidden();
	});
});
