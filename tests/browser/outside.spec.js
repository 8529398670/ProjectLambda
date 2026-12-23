// What a page can load from the sites in its allowed_hosts, and from others.
import { expect , frameOf , test } from "./fixtures.js";

const LISTED = "https://pictures.example.com";
const OTHER = "https://evil.example.org";
const DOT = "<svg xmlns='http://www.w3.org/2000/svg' width='1' height='1'/>";
const KINDS = { picture: [ "image/svg+xml" , DOT ] , style: [ "text/css" , "a{}" ] , script: [ "text/javascript" , "window.outsideRan = true;" ] , data: [ "text/plain" , "hello" ] };

// tryAll loads one thing of each kind from a site, and says what became of it.
const tryAll = ( frame , site ) => frame.evaluate( async ( site ) => {
	const blocked = [];
	const note = ( event ) => blocked.push( event.effectiveDirective.replace( "-elem" , "" ) );
	document.addEventListener( "securitypolicyviolation" , note );
	const loads = ( name , properties ) => new Promise( ( resolve ) => {
		const element = Object.assign( document.createElement( name ) , properties );
		element.onload = () => resolve( "loaded" );
		element.onerror = () => resolve( "failed" );
		document.head.append( element );
	} );
	const got = {
		picture: await loads( "img" , { src: site + "/picture" } ),
		style: await loads( "link" , { rel: "stylesheet" , href: site + "/style" } ),
		script: await loads( "script" , { src: site + "/script" } ),
		data: await fetch( site + "/data" ).then( ( answer ) => answer.text() ).catch( () => "failed" ),
	};
	try { new WebSocket( site.replace( "https" , "wss" ) + "/socket" ).onerror = () => {}; } catch { /* Some browsers throw. */ }
	await new Promise( ( resolve ) => setTimeout( resolve , 200 ) );
	document.removeEventListener( "securitypolicyviolation" , note );
	return { ...got , ran: window.outsideRan === true , blocked: [ ...new Set( blocked ) ].sort() };
} , site );

test( "a page loads everything but scripts from the sites it lists" , async ( { owner , context } ) => {
	const asked = [];
	await context.route( /^https:\/\/(pictures\.example\.com|evil\.example\.org)\// , ( route ) => {
		asked.push( route.request().url() );
		const [ contentType , body ] = KINDS[ new URL( route.request().url() ).pathname.slice( 1 ) ];
		return route.fulfill( { contentType , body , headers: { "Access-Control-Allow-Origin": "*" } } );
	} );
	await owner.goto( "/test" );
	const frame = await frameOf( owner );
	expect( await tryAll( frame , LISTED ) ).toEqual( { picture: "loaded" , style: "loaded" , script: "failed" , data: "hello" , ran: false , blocked: [ "script-src" ] } );
	expect( asked.sort() ).toEqual( [ "data" , "picture" , "style" ].map( ( kind ) => `${LISTED}/${kind}` ) );

	const got = await tryAll( frame , OTHER );
	expect( got ).toEqual( { picture: "failed" , style: "failed" , script: "failed" , data: "failed" , ran: false , blocked: [ "connect-src" , "img-src" , "script-src" , "style-src" ] } );
	// A page that lists nothing gets nothing from either.
	await owner.goto( "/hostile" );
	expect( ( await tryAll( await frameOf( owner ) , LISTED ) ).blocked ).toEqual( [ "connect-src" , "img-src" , "script-src" , "style-src" ] );
	expect( asked ).toHaveLength( 3 );
} );
