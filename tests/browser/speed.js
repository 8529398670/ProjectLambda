// How long the board takes with 500 cards, here and in the older TodoBoard, which is an
// app of its own. Both are filled with the same cards in new folders, and each request
// takes 60 ms longer. Nothing else should run meanwhile.
//
//   node tests/browser/speed.js [folder of the older TodoBoard]
//
// Without the folder, only the board here is measured. The older one needs Go.
import { execFile , spawn } from "node:child_process";
import { mkdir , mkdtemp , readFile , rm , writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import path from "node:path";
import { setTimeout as sleep } from "node:timers/promises";
import { promisify } from "node:util";
import * as browsers from "playwright";
import { freePort , TestHost , Tunnel } from "./host.js";

const run = promisify( execFile );
const [ CARDS , DELAY , TIMES ] = [ 500 , 60 , Number( process.env.TIMES ?? 10 ) ];
const LISTS = [ "To do" , "Doing" , "Done" ];
const WORDS = "milk bread letter garden window bicycle paint ticket doctor birthday lamp report train kitchen blanket".split( " " );

const cards = Array.from( { length: CARDS } , ( _ , at ) => ( {
	title: `Card ${at + 1}: ${WORDS[ at % 15 ]} and ${WORDS[ at * 7 % 13 ]}`,
	note: `A few words about ${WORDS[ at * 11 % 15 ]}, which take a line or two in the panel of the card.`,
	list: at % 3,
	done: at % 5 === 0,
} ) );

// Each board says how to fill it, how to sign in, and where things are.

const here = {
	name: "this board",
	async start() {
		this.host = await TestHost.start();
		const browser = await browsers.chromium.launch();
		const page = await browser.newPage();
		await this.signIn( page );
		await page.goto( `${this.host.address}/todo` );
		const frame = await this.place( page );
		await frame.evaluate( async ( cards ) => {
			const changes = cards.map( ( { list , ...card } , at ) => ( {
				verb: "docs.create",
				input: { collection: "cards" , data: { ...card , list: [ "todo" , "doing" , "done" ][ list ] , order: ( at + 1 ) * 1024 } },
			} ) );
			for ( let at = 0; at < changes.length; at += 100 ) await host.docs.batch( changes.slice( at , at + 100 ) );
		} , cards );
		await browser.close();
		this.host.tunnel.delay = DELAY;
		this.address = `${this.host.address}/todo`;
	},
	async signIn( page ) {
		await this.host.client.Owner.catchUp();
		await page.goto( await this.host.link() );
		await page.locator( "#sign-in-button" ).click();
		await page.locator( ".shell-app" ).first().waitFor();
	},
	cards: ( page ) => page.frameLocator( "#frame-place iframe" ).locator( ".face" ),
	async place( page ) {
		await page.frameLocator( "#frame-place iframe" ).locator( "html[data-started]" ).waitFor();
		return page.frames().find( ( frame ) => frame.parentFrame() === page.mainFrame() );
	},
	card: "[data-card=\"ID\"]",
	id: "data-card",
	lists: ".list-cards",
	tick: ".face-tick",
	handle: ".face-handle",
	stop() { return this.host.stop(); },
};

const older = {
	name: "older board",
	async start( from ) {
		this.folder = await mkdtemp( path.join( tmpdir() , "older-" ) );
		const program = path.join( this.folder , "todoboard" );
		await run( "go" , [ "build" , "-o" , program , "." ] , { cwd: from } );
		await mkdir( path.join( this.folder , "config" ) );
		const manage = ( ...words ) => run( program , words , { cwd: this.folder } ).then( ( { stdout } ) => stdout );
		await manage( "config" , "init" , "-dir" , path.join( this.folder , "config" ) );
		const port = await freePort();
		const settings = { "server.port": port , "server.app_dir": path.join( this.folder , "data" ) , "server.rate_limit_max": 100000 , "server.secure_cookies": false };
		for ( const [ name , value ] of Object.entries( settings ) ) await manage( "config" , "set" , name , String( value ) );
		if ( !( await readFile( path.join( this.folder , "config/config.yaml" ) , "utf8" ) ).includes( this.folder ) ) throw new Error( "the older board would use another folder" );
		this.process = spawn( program , [] , { cwd: this.folder , stdio: "ignore" } );
		for ( let tries = 0; tries < 200 && !await fetch( `http://127.0.0.1:${port}/` ).catch( () => null ); tries++ ) await sleep( 50 );
		this.tunnel = await Tunnel.open( port );
		const linkIn = ( text ) => text.match( /\/login\/[^\s"]+/ )[ 0 ];
		this.link = this.tunnel.address + linkIn( await manage( "manage" , "reissue-login" , "-user-id" , "1" , "-uses" , "unlimited" ) );
		const key = ( await manage( "manage" , "create-key" , "-user-id" , "1" , "-name" , "speed" , "-role" , "admin" ) ).match( /Bearer ([^"\s]+)/ )[ 1 ];
		const ask = async ( where , body ) => {
			const answer = await fetch( `http://127.0.0.1:${port}/api/boards${where}` , {
				method: body ? "POST" : "GET",
				headers: { "Authorization": `Bearer ${key}` , "Content-Type": "application/json" },
				body: body && JSON.stringify( body ),
			} );
			if ( !answer.ok ) throw new Error( `${where}: ${answer.status} ${await answer.text()}` );
			return answer.json();
		};
		const board = await ask( "" , { title: "Speed" , lists: LISTS } );
		const { lists } = ( await ask( `/${board.id}` ) ).board;
		for ( const { title , note , list , done } of cards ) await ask( `/${board.id}/cards` , { title , description: note , done , list_id: lists[ list ].id } );
		this.tunnel.delay = DELAY;
		this.address = `${this.tunnel.address}/b/${board.slug}`;
	},
	async signIn( page ) {
		await page.goto( this.link );
		await page.locator( "#login-confirm-button" ).click();
		await page.waitForFunction( () => !location.pathname.startsWith( "/login" ) );
		await page.waitForLoadState( "load" );
		await sleep( 1000 );
	},
	cards: ( page ) => page.locator( ".card-face" ),
	place: async ( page ) => page.mainFrame(),
	card: "[data-card-id=\"ID\"]",
	id: "data-card-id",
	lists: ".kanban-cards",
	tick: ".status-done",
	handle: ".card-title",
	async stop() {
		const ended = new Promise( ( resolve ) => this.process.once( "exit" , resolve ) );
		this.process.kill( "SIGTERM" );
		await ended;
		this.tunnel.close();
		await rm( this.folder , { recursive: true } );
	},
};

// watch notes when a page or its frame has drawn all cards. Playwright itself looks only
// twice a second.
async function watch( context , board ) {
	await context.addInitScript( ( [ card , count ] ) => {
		const look = () => {
			if ( document.querySelectorAll( `[${card}]` ).length < count ) return requestAnimationFrame( look );
			// The frame that shows them is drawn after this.
			requestAnimationFrame( () => { window.drawnAt = Date.now(); } );
		};
		look();
	} , [ board.id , CARDS ] );
}

async function open( page , board ) {
	const start = Date.now();
	await page.goto( board.address , { waitUntil: "commit" } );
	await board.cards( page ).nth( CARDS - 1 ).waitFor( { state: "attached" } );
	const frame = await board.place( page );
	await frame.waitForFunction( () => window.drawnAt );
	return await frame.evaluate( () => window.drawnAt ) - start;
}

// tick gives the time from a press until the card shows it.
const tick = ( frame , board , at ) => frame.evaluate( async ( [ { card , id , tick } , at ] ) => {
	const face = document.querySelectorAll( `[${id}]` )[ at ];
	const button = () => document.querySelector( `${card.replace( "ID" , face.getAttribute( id ) )} ${tick}` );
	const before = button().getAttribute( "aria-pressed" );
	const start = performance.now();
	button().click();
	while ( button()?.getAttribute( "aria-pressed" ) === before ) await new Promise( requestAnimationFrame );
	return performance.now() - start;
} , [ { card: board.card , id: board.id , tick: board.tick } , at ] );

// move drags the first card of the first list to the next list, and gives the time from
// letting go until it is there and nothing is dragged any more.
async function move( page , frame , board ) {
	const [ from , to ] = [ 0 , 1 ].map( ( at ) => frame.locator( board.lists ).nth( at ) );
	const handle = await from.locator( board.handle ).first().boundingBox();
	const target = await to.locator( `[${board.id}]` ).nth( 1 ).boundingBox();
	await frame.evaluate( ( { id , lists } ) => {
		const card = document.querySelector( `${lists} [${id}]` ).getAttribute( id );
		window.moved = new Promise( ( resolve ) => {
			addEventListener( "pointerup" , async () => {
				const start = performance.now();
				const isThere = () => document.querySelectorAll( lists )[ 1 ].querySelector( `[${id}="${card}"]` ) && !document.querySelector( ".sortable-fallback, .sortable-drag" );
				do await new Promise( requestAnimationFrame ); while ( !isThere() );
				resolve( performance.now() - start );
			} , { capture: true , once: true } );
		} );
	} , { id: board.id , lists: board.lists } );
	const start = { x: handle.x + Math.min( handle.width / 2 , 40 ) , y: handle.y + handle.height / 2 };
	const end = { x: target.x + target.width / 2 , y: target.y + target.height * 0.7 };
	await page.mouse.move( start.x , start.y );
	await page.mouse.down();
	for ( let step = 1; step <= 15; step++ ) {
		await page.mouse.move( start.x + ( end.x - start.x ) * step / 15 , start.y + ( end.y - start.y ) * step / 15 );
		await sleep( 15 );
	}
	await sleep( 200 );
	await page.mouse.up();
	return frame.evaluate( () => window.moved );
}

// search types one more letter, and gives the time until the number found is another.
const search = ( frame , text ) => frame.evaluate( async ( text ) => {
	const [ field , found ] = [ "search-field" , "search-found" ].map( ( id ) => document.getElementById( id ) );
	const before = found.textContent;
	const start = performance.now();
	field.value = text;
	field.dispatchEvent( new Event( "input" ) );
	while ( found.textContent === before ) await new Promise( requestAnimationFrame );
	return performance.now() - start;
} , text );

async function measure( type , board ) {
	const times = { "first opening": [] , "opening again": [] , "ticking off": [] , "moving": [] , "searching": [] };
	const browser = await browsers[ type ].launch();
	for ( let round = 0; round < TIMES; round++ ) {
		const context = await browser.newContext( { viewport: { width: 1280 , height: 800 } } );
		await watch( context , board );
		const page = await context.newPage();
		await board.signIn( page );
		times[ "first opening" ].push( await open( page , board ) );
		await sleep( 500 );
		await page.goto( "about:blank" );
		times[ "opening again" ].push( await open( page , board ) );
		const frame = await board.place( page );
		await sleep( 500 );
		times[ "ticking off" ].push( await tick( frame , board , 3 ) );
		await sleep( 500 );
		times.moving.push( await move( page , frame , board ) );
		await sleep( 500 );
		if ( board === here ) times.searching.push( await search( frame , [ "mil" , "bre" , "lam" ][ round % 3 ] ) );
		await context.close();
	}
	await browser.close();
	return times;
}

const middle = ( times ) => times.toSorted( ( a , b ) => a - b )[ Math.floor( times.length / 2 ) ];

const from = process.argv[ 2 ];
const boards = from ? [ here , older ] : [ here ];
try {
	for ( const board of boards ) await board.start( from );
	for ( const type of ( process.env.BROWSERS ?? "chromium firefox webkit" ).split( " " ) ) {
		for ( const board of boards ) {
			for ( const [ name , times ] of Object.entries( await measure( type , board ) ) ) {
				if ( times.length === 0 ) continue;
				const [ least , most ] = [ Math.min( ...times ) , Math.max( ...times ) ].map( Math.round );
				console.log( `${type.padEnd( 9 )} ${board.name.padEnd( 12 )} ${name.padEnd( 14 )} ${String( Math.round( middle( times ) ) ).padStart( 5 )} ms  (${least} to ${most})` );
			}
		}
	}
} finally {
	for ( const board of boards ) await board.stop().catch( () => {} );
}
