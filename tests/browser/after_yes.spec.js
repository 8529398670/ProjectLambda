// What the host says after a yes, or for a line that goes into a terminal.
import { expect , fromMenu , test } from "./fixtures.js";
import { make , openApp , read , run } from "./share.js";
import { set , syncAll } from "./forging.js";
test.use( { isAlone: "after_yes" } );
test.setTimeout( 240_000 );

// What goes back is worked out again after the yes, from what the host says then.
for ( const isLying of [ false , true ] ) test( `going back, ${isLying ? "and the host gives notes from longer ago after the yes" : "with an honest host"}` , async ( { owner , host } ) => {
	const [ a , b ] = [ `ga-${isLying}` , `gb-${isLying}` ];
	const mine = await openApp( owner , host );
	await make( mine , `first-${isLying}` );
	await make( mine , a ); await set( mine , a , "a2" );
	await make( mine , b ); await set( mine , b , "b2" );
	await set( mine , a , "a3" );
	await syncAll( owner );
	const said = await owner.evaluate( async ( isLying ) => {
		const page = Page.current;
		await Past.load( page , {} );
		const list = Past.list;
		const early = list.items[ 5 ];
		await Past.visit( list , list.items[ 1 ] );
		await new Promise( ( done ) => { setTimeout( done , 1000 ); } );
		const asked = [];
		let isYes = false;
		Ask.show = async ( heading , text ) => { asked.push( text ); isYes = true; return true; };
		const { ask } = Undo;
		Undo.ask = function( page , verb , input , ...rest ) {
			return ask.call( this , page , verb , isLying && isYes && verb === "docs.since" ? { ...input , at: early.action } : input , ...rest );
		};
		let code = "";
		try { await Past.goBack(); } catch ( error ) { code = error.code ?? String( error ); }
		Undo.ask = ask;
		const collection = Docs.collection( page , { collection: "cards" } );
		await Docs.sync( page , collection );
		const copy = Docs.copy( page , collection );
		return { asked , code , names: list.items.map( ( { what } ) => what ).slice( 0 , 7 ) , now: Object.fromEntries( [ ...copy.docs.values() ].map( ( doc ) => [ doc.item.id , doc.item.deleted ? "DELETED" : copy.dataOf( doc ).title ] ) ) };
	} , isLying );
	// With the lie nothing changes at all.
	expect( [ said.now[ a ] , said.now[ b ] , said.code ] ).toEqual( isLying ? [ "a3" , "b2" , "changed" ] : [ "a2" , "b2" , "" ] );
});

// The line for a terminal, with what the host says in it.
for ( const where of [ "slug" , "start" ] ) test( `the command for Claude Code, with a ${where} of the host in it` , async ( { owner , host } ) => {
	await openApp( owner , host );
	await fromMenu( owner , "#bar-claude" );
	const body = owner.locator( "#manage-body" );
	const field = ( name ) => body.getByLabel( name , { exact: true } );
	await field( "Name" ).waitFor();
	if ( where === "slug" ) {
		// The form asked for the choices already, so it opens again with the lie.
		await owner.evaluate( () => {
			const { send } = Transport;
			Transport.send = async function( verb , ...rest ) {
				const answer = await send.call( this , verb , ...rest );
				if ( verb === "api_keys.choices" ) for ( const one of answer.accounts ) for ( const app of one.apps ) app.slug = `${app.slug}; echo OWNED; #`;
				return answer;
			};
		});
		await owner.evaluate( () => Manage.enter( () => Connectors.form( [ Page.current?.app.id ] ) ) );
		await field( "What it is for" ).waitFor( { timeout: 3000 } ).catch( () => {} );
	} else {
		await owner.evaluate( () => {
			const { send } = Transport;
			Transport.send = async function( verb , ...rest ) {
				const answer = await send.call( this , verb , ...rest );
				return verb === "api_keys.make" ? { ...answer , start: `x"; echo OWNED; echo ".${answer.id}` } : answer;
			};
		});
	}
	if ( where === "slug" ) await owner.evaluate( () => { for ( const select of document.querySelectorAll( "#manage-body select" ) ) if ( [ ...select.options ].some( ( { value } ) => value === "app" ) ) { select.value = "app"; select.dispatchEvent( new Event( "change" ) ); } } );
	await field( "Name" ).fill( "Laptop" );
	await body.locator( "form" ).getByRole( "button" , { name: "Connect Claude" } ).click();
	await expect( owner.locator( "#problem" ) ).toContainText( "that is not right" );
	await expect( field( "For Claude Code" ) ).toHaveCount( 0 );
});
