// Opens the shell when the host does not answer. It keeps the shell's own files, all of one
// version, and nothing of any person: what the shell keeps of pages and docs is sealed, and is
// not here. Every other request goes to the host as if this were not there.

// The host writes both of these.
const VERSION = "";
const PAGES = [];

const CACHE = `lambda-shell ${VERSION}`;
const PAGE = "/_host/sign-in";
const FILES = "/_host/shell/kept.json";
const SAVED = "/_host/saved/";

// How long the host has to answer, in milliseconds.
const WAITS = 3000;

// What a page can do that this browser kept. It has all of its files in it, so there is no
// address for it to load anything from, or to send anything to.
const policyOf = ( map , wasm ) => [
	"default-src 'none'",
	`script-src data:${map && ` '${map}'`}${wasm ? " 'wasm-unsafe-eval'" : ""}`,
	"style-src data:",
	"img-src data: blob:",
	"media-src data: blob:",
	"font-src data:",
	"worker-src blob:",
	"form-action 'none'",
	"base-uri 'none'",
	"frame-ancestors 'self'",
].join( "; " );

const isOwn = ( path ) => path.startsWith( "/_host/shell/" ) || path.startsWith( "/_host/lib/" );
const isPage = ( path ) => PAGES.includes( path ) || path.startsWith( "/_host/notices/" ) || path !== "/_host" && !path.startsWith( "/_host/" );

// ask gets something of this version from the host, or fails.
async function ask( address ) {
	const answer = await fetch( address , { cache: "no-store" } );
	if ( !answer.ok || answer.headers.get( "lambda-version" ) !== VERSION ) throw new Error( `${address} is of another version` );
	return answer;
}

// save has all files or none, so there is no version with one missing.
async function save() {
	const [ page , kept ] = await Promise.all( [ ask( PAGE ) , ask( `${FILES}?v=${VERSION}` ) ] );
	const { files } = await kept.json();
	const cache = await caches.open( CACHE );
	await Promise.all( Object.entries( files ).map( async ( [ path , [ type , body ] ] ) => {
		const bytes = Uint8Array.from( atob( body ) , ( letter ) => letter.charCodeAt( 0 ) );
		await cache.put( path , new Response( bytes , { headers: { "content-type": type , "x-content-type-options": "nosniff" } } ) );
	}));
	await cache.put( PAGE , page );
	await skipWaiting();
}

async function begin() {
	for ( const name of await caches.keys() ) if ( name.startsWith( "lambda-shell " ) && name !== CACHE ) await caches.delete( name );
	await clients.claim();
}

async function find( path ) {
	return await caches.has( CACHE ) ? ( await caches.open( CACHE ) ).match( path , { ignoreVary: true } ) : undefined;
}

// open gives the shell's page from the host, or the one that is kept if the host is away.
async function open( request ) {
	const asked = fetch( request );
	let timer;
	const late = new Promise( ( resolve ) => { timer = setTimeout( resolve , WAITS , null ); } );
	const answer = await Promise.race( [ asked.catch( () => null ) , late ] );
	clearTimeout( timer );
	if ( answer && answer.status < 500 ) return answer;
	return await find( PAGE ) ?? answer ?? asked;
}

// own gives a file of the shell. One with a version in its address is only ever of that version.
async function own( request , { pathname , search } ) {
	if ( search === `?v=${VERSION}` ) return await find( pathname ) ?? fetch( request );
	try { return await fetch( request ); } catch ( error ) {
		const kept = search.startsWith( "?v=" ) ? undefined : await find( pathname );
		if ( kept ) return kept;
		throw error;
	}
}

// around gives the empty page around one that this browser kept. The shell puts the locked frame
// into it, which takes over its policy.
function around( { searchParams } ) {
	const map = searchParams.get( "map" ) ?? "";
	if ( map !== "" && !/^sha256-[A-Za-z0-9+/]{43}=$/.test( map ) ) return new Response( null , { status: 404 } );
	return new Response( "<!doctype html><title></title>" , { headers: {
		"content-type": "text/html; charset=utf-8",
		"content-security-policy": policyOf( map , searchParams.get( "wasm" ) === "true" ),
		"referrer-policy": "no-referrer",
		"x-content-type-options": "nosniff",
	}});
}

// tell shows a notification. An iPhone does that by itself, and this is the same for the others.
async function tell( data ) {
	const { notification , app_badge } = data.json();
	const { title , body , navigate , tag } = notification;
	// A browser that counts those with nothing to show stops bringing any.
	await registration.showNotification( title , { body , tag , renotify: tag !== "" , data: { navigate } } );
	await navigator.setAppBadge?.( Number( app_badge ) );
}

// lead opens what a notification is about, in a window of the shell if there is one.
async function lead( { navigate } ) {
	const address = new URL( navigate );
	if ( address.origin !== location.origin ) return;
	const [ there ] = ( await clients.matchAll( { type: "window" } ) ).filter( ( { frameType } ) => frameType === "top-level" );
	if ( !there ) return clients.openWindow( address.href );
	there.postMessage( { visit: address.pathname } );
	await there.focus();
}

addEventListener( "push" , ( event ) => event.waitUntil( tell( event.data ) ) );
addEventListener( "notificationclick" , ( event ) => {
	event.notification.close();
	event.waitUntil( lead( event.notification.data ) );
});
addEventListener( "install" , ( event ) => event.waitUntil( save() ) );
addEventListener( "activate" , ( event ) => event.waitUntil( begin() ) );
addEventListener( "fetch" , ( event ) => {
	const { request } = event;
	const address = new URL( request.url );
	if ( request.method !== "GET" || address.origin !== location.origin ) return;
	const { pathname: path } = address;
	if ( request.mode !== "navigate" ) {
		if ( isOwn( path ) ) event.respondWith( own( request , address ) );
		return;
	}
	if ( path === SAVED && request.destination === "iframe" ) event.respondWith( around( address ) );
	else if ( request.destination === "document" && isPage( path ) ) event.respondWith( open( request ) );
});
