// Keys for scripts: making one on the screen, using it without a browser, and stopping it. And a
// service account with a key of its own.
import { expect , test } from "./fixtures.js";

// Its people and keys are not those of the other files.
test.use( { isAlone: "api_keys" , isReadable: true } );

const body = ( page ) => page.locator( "#manage-body" );
const button = ( page , name ) => body( page ).getByRole( "button" , { name , exact: true } );
const row = ( page , name ) => body( page ).locator( ".shell-row" , { hasText: name } );
const said = ( page ) => page.locator( "#manage-said" );

// ask is a script: it has the address and the key, and no cookie.
async function ask( host , key , verb , input = {} ) {
	const answer = await fetch( `${host.address}/_host/api` , {
		method: "POST",
		headers: { "Content-Type": "application/json" , Authorization: `Bearer ${key}` },
		body: JSON.stringify( { verb , input } ),
	});
	const { result , error } = await answer.json();
	return error?.code ?? result;
}

async function made( page ) {
	const field = body( page ).getByLabel( "Key" , { exact: true } );
	await field.waitFor();
	return field.inputValue();
}

async function sure( place , name ) {
	await place.getByRole( "button" , { name , exact: true } ).click();
	await place.getByRole( "button" , { name: "Press again" } ).click();
}

test( "a key is made with ticks, used, given more time and stopped" , async ( { owner , host } ) => {
	await owner.goto( `${host.address}/_host/account` );
	await owner.getByRole( "link" , { name: "Show my keys" } ).click();
	await expect( body( owner ) ).toContainText( "There are no keys yet." );
	await button( owner , "Make a key" ).click();
	await body( owner ).getByLabel( "Name" , { exact: true } ).fill( "Backup script" );
	await body( owner ).getByLabel( "What it can open" ).selectOption( "ticked" );
	await body( owner ).getByLabel( "reports" , { exact: true } ).selectOption( "write" );
	await body( owner ).getByLabel( "test/lambdas/echo" ).check();
	await button( owner , "Make a key" ).click();
	const key = await made( owner );

	const doc = await ask( host , key , "docs.create" , { collection: "reports" , data: { title: "by a script" } } );
	expect( doc.id ).toBeTruthy();
	expect( await ask( host , key , "docs.list" , { collection: "cards" } ) ).toBe( "not_listed" );
	expect( ( await ask( host , key , "lambdas.call" , { lambda: "test/lambdas/echo" , input: { a: 1 } } ) ).input ).toEqual( { a: 1 } );
	expect( await ask( host , key , "lambdas.call" , { lambda: "test/lambdas/docs" , input: { requests: [] } } ) ).toBe( "not_listed" );

	await owner.goto( `${host.address}/_host/keys` );
	await expect( row( owner , "Backup script" ) ).toContainText( "Last used" );
	await expect( body( owner ) ).not.toContainText( key.split( "." )[ 2 ] );
	await button( owner , "Give it more time" ).click();
	await expect( said( owner ) ).toHaveText( "Saved." );
	await sure( row( owner , "Backup script" ) , "Stop it" );
	await expect( said( owner ) ).toContainText( "The key is stopped." );
	await expect( body( owner ) ).toContainText( "There are no keys yet." );
	expect( await ask( host , key , "docs.list" , { collection: "reports" } ) ).toBe( "key_ended" );
});

test( "a service account has a key and nobody in it" , async ( { owner , host } ) => {
	await owner.goto( `${host.address}/_host/people` );
	await button( owner , "Add a service account" ).click();
	await body( owner ).getByLabel( "Name" , { exact: true } ).fill( "Printer" );
	await button( owner , "Add a service account" ).click();
	await expect( said( owner ) ).toContainText( "Added." );
	await row( owner , "Printer" ).click();
	await expect( body( owner ) ).toContainText( "Nobody can sign in to it" );
	await expect( button( owner , "Make a sign-in link" ) ).toHaveCount( 0 );
	await button( owner , "Make a key" ).click();
	await body( owner ).getByLabel( "Name" , { exact: true } ).fill( "Label printer" );
	await button( owner , "Make a key" ).click();
	const key = await made( owner );
	expect( ( await ask( host , key , "people.me" ) ).name ).toBe( "Printer" );
	await owner.goto( `${host.address}/_host/people` );
	await row( owner , "Printer" ).click();
	await sure( body( owner ) , "Remove from this instance" );
	await expect( row( owner , "Printer" ) ).toHaveCount( 0 );
	expect( await ask( host , key , "people.me" ) ).toBe( "key_ended" );
});
