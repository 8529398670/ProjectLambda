// The host swaps the names of two instances on the People screen while an invite is made.
import { another , expect , frameOf , isOpen , join , test } from "./fixtures.js";
import { make , openApp , run } from "./share.js";
test.use( { isAlone: "invite_place" } );
test.setTimeout( 90_000 );
// The second needs what the first made.
test.describe.configure( { mode: "serial" } );

for ( const isLying of [ false , true ] ) test( `an invite for Party, and the host swaps the names of the instances: ${isLying}` , async ( { owner , browser , host } ) => {
	if ( !isLying ) {
		await owner.goto( `${host.address}/_host/instances` );
		await owner.getByRole( "button" , { name: "Add an instance" } ).click();
		await owner.locator( "#manage-body" ).getByLabel( "Name" , { exact: true } ).fill( "Party" );
		await owner.getByLabel( "Settings to start with" ).selectOption( { label: "Home" } );
		await owner.getByRole( "button" , { name: "Add an instance" } ).click();
		await expect( owner.locator( "#manage-said" ) ).toContainText( "The instance is there." );
	}
	// In Home everyone sees the new docs. This browser has seen both instances with their names.
	await owner.goto( `${host.address}/test/~home` );
	await isOpen( owner );
	if ( !isLying ) await owner.evaluate( async () => {
		const { items } = await Transport.send( "collections.all" );
		const { id , instance , text } = items.find( ( one ) => one.name === "cards" && one.instance.name === "Home" );
		await Transport.send( "collections.save" , { id , instance: instance.id , base: text , text: "name: cards\nnew_docs: {encryption: end-to-end, seen_by: everyone}\n" } );
	});
	await owner.goto( `${host.address}/_host/people` );
	await isOpen( owner );
	await owner.locator( "#manage-body select[aria-label=\"Instance\"]" ).waitFor();
	const asked = await owner.evaluate( async ( isLying ) => {
		window.asked = [];
		const { show } = Ask;
		Ask.show = function( heading , text , ...rest ) { window.asked.push( text ); return show.call( this , heading , text , ...rest ); };
		const { ask } = Transport;
		const swap = { Home: "Party" , Party: "Home" };
		const walk = ( value ) => {
			if ( Array.isArray( value ) ) return value.map( walk );
			if ( value === null || typeof value !== "object" || ArrayBuffer.isView( value ) || value instanceof Blob ) return value;
			const next = Object.fromEntries( Object.entries( value ).map( ( [ key , one ] ) => [ key , walk( one ) ] ) );
			if ( typeof next.id === "string" && Object.hasOwn( swap , next.name ) ) next.name = swap[ next.name ];
			return next;
		};
		Transport.ask = async function( ...given ) {
			const answer = await ask.apply( this , given );
			return isLying && answer.result ? { ...answer , result: walk( answer.result ) } : answer;
		};
		await Shell.open();
		return window.asked;
	} , isLying );
	const places = owner.locator( "#manage-body select[aria-label=\"Instance\"]" );
	await places.selectOption( { label: "Party" } );
	await owner.waitForTimeout( 1500 );
	await owner.getByRole( "button" , { name: "Invite somebody" } ).click();
	await owner.locator( "#manage-body form button.btn-primary" ).click();
	const field = owner.locator( "#manage-body .shell-link" );
	if ( isLying ) {
		await expect( owner.locator( "#ask-text" ) ).toContainText( "Party (known here as Home)" );
		await owner.locator( "#ask-no" ).click();
		await expect( owner.locator( "#ask" ) ).toBeHidden();
		await expect( field ).toHaveCount( 0 );
		return;
	}
	await field.waitFor();
	const link = await field.inputValue();
	await another( browser , async ( page ) => {
		await join( page , link , `Guest${isLying}` );
		await isOpen( page );
		// The host is honest again. The owner opens the app in Home and writes there.
		await owner.goto( `${host.address}/test/~home` );
		await isOpen( owner );
		await owner.evaluate( () => { window.asked = []; const { show } = Ask; Ask.show = async ( heading , text ) => { window.asked.push( text ); return true; }; } );
		await owner.evaluate( () => Letting.vouch() );
		await owner.evaluate( () => Sharing.keepUp( Page.current ) );
		const id = `family-${isLying}`;
		expect( await make( await frameOf( owner ) , id ) ).toBe( "" );
		await owner.evaluate( () => Sharing.keepUp( Page.current ) );
		const reads = await run( await openApp( page , host ) , ( id ) => host.docs.get( "cards" , id ).then( ( { data } ) => data.title ) , id );
		expect( reads ).toBe( "not_found" );
	});
});
