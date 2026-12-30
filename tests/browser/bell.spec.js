// Notifications, from the page that sends one to the service worker that shows it. The program
// that brings them to a push service is another one here, so the test reads what would leave.
import { createDecipheriv , createECDH , hkdfSync , randomBytes } from "node:crypto";
import { mkdir , mkdtemp , readFile , readdir , writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import path from "node:path";
import { test as base , expect , fromMenu } from "./fixtures.js";
import { TestHost } from "./host.js";
import { openApp , run } from "./share.js";

const CURL = `#!/usr/bin/env node
const { copyFileSync , renameSync , writeFileSync } = require( "node:fs" );
let text = "";
process.stdin.on( "data" , ( part ) => { text += part; } ).on( "end" , () => {
	const place = __dirname + "/came/" + Date.now() + "-" + process.pid;
	const file = /data-binary = "@(.*)"/.exec( text );
	// The host also asks other sites for its own address.
	if ( !file ) return process.stdout.write( "201" );
	copyFileSync( file[ 1 ] , place + ".body" );
	writeFileSync( place + ".part" , text );
	renameSync( place + ".part" , place + ".sent" );
	process.stdout.write( "201" );
});
`;

const test = base.extend( {
	host: [ async ( {} , use ) => {
		const folder = await mkdtemp( path.join( tmpdir() , "curl-" ) );
		await mkdir( path.join( folder , "came" ) );
		await writeFile( path.join( folder , "curl" ) , CURL , { mode: 0o700 } );
		const before = process.env.PATH;
		process.env.PATH = `${folder}${path.delimiter}${before}`;
		const host = await TestHost.start( { requests: 20_000 } );
		process.env.PATH = before;
		host.came = path.join( folder , "came" );
		await use( host );
		await host.stop();
	} , { scope: "worker" , timeout: 60_000 } ],
});
// The small browser that the others run in says that notifications are blocked, whatever is allowed.
// This one is the whole browser, and opens no window either.
test.use( { isAlone: "bell" , channel: "chromium" } );
test.skip( ( { browserName } ) => browserName !== "chromium" , "only this one can be handed a push" );

// Device is the push service's side of a browser, and opens what the host sealed for it.
class Device {
	constructor() {
		this.key = createECDH( "prime256v1" );
		this.key.generateKeys();
		this.auth = randomBytes( 16 );
		this.seen = new Set();
	}

	// use has a page subscribe to this one, because a browser of a test has no push service.
	async use( page ) {
		await page.addInitScript( ( { p256dh , auth } ) => {
			const made = { endpoint: "https://web.push.apple.com/test-device" , unsubscribe: async () => { localStorage.removeItem( "test-push" ); return true; } , toJSON: () => ( { endpoint: made.endpoint , keys: { p256dh , auth } } ) };
			PushManager.prototype.subscribe = async () => { localStorage.setItem( "test-push" , "yes" ); return made; };
			PushManager.prototype.getSubscription = async () => localStorage.getItem( "test-push" ) ? made : null;
		} , { p256dh: this.key.getPublicKey( "base64url" ) , auth: this.auth.toString( "base64url" ) } );
	}

	// next waits for the next one, and gives what is in it and the headers that came with it.
	async next( host ) {
		let name;
		await expect.poll( async () => {
			name = ( await readdir( host.came ) ).filter( ( one ) => one.endsWith( ".sent" ) && !this.seen.has( one ) ).sort()[ 0 ];
			return name;
		} , { timeout: 15_000 } ).toBeTruthy();
		this.seen.add( name );
		const settings = await readFile( path.join( host.came , name ) , "utf8" );
		const text = this.open( await readFile( path.join( host.came , name.replace( ".sent" , ".body" ) ) ) );
		return { settings , text , ...JSON.parse( text ) };
	}

	open( body ) {
		const salt = body.subarray( 0 , 16 );
		const theirs = body.subarray( 21 , 21 + body[ 20 ] );
		const info = Buffer.concat( [ Buffer.from( "WebPush: info\0" ) , this.key.getPublicKey() , theirs ] );
		const secret = hkdfSync( "sha256" , this.key.computeSecret( theirs ) , this.auth , info , 32 );
		const make = ( name , size ) => Buffer.from( hkdfSync( "sha256" , secret , salt , Buffer.from( `Content-Encoding: ${name}\0` ) , size ) );
		const sealed = body.subarray( 21 + body[ 20 ] );
		const cipher = createDecipheriv( "aes-128-gcm" , make( "aes128gcm" , 16 ) , make( "nonce" , 12 ) );
		cipher.setAuthTag( sealed.subarray( -16 ) );
		const plain = Buffer.concat( [ cipher.update( sealed.subarray( 0 , -16 ) ) , cipher.final() ] );
		return plain.subarray( 0 , plain.lastIndexOf( 2 ) ).toString();
	}
}

const body = ( page ) => page.locator( "#manage-body" );
const button = ( page , name ) => body( page ).getByRole( "button" , { name , exact: true } );
const notify = ( frame , notice ) => run( frame , ( notice ) => host.notify( notice ) , notice );

async function choices( page , host ) {
	await page.goto( `${host.address}/_host/notices` );
	await button( page , "What reaches me" ).click();
	await body( page ).getByRole( "heading" , { name: "Quiet hours" } ).waitFor();
}

test( "an app tells somebody something, on the device and in the list" , async ( { owner , host , context } ) => {
	const device = new Device();
	await context.grantPermissions( [ "notifications" ] , { origin: host.address } );
	await device.use( owner );
	let frame = await openApp( owner , host );
	await expect( owner.locator( "#bar-notices" ) ).toBeHidden();
	expect( await notify( frame , { title: "Card due" , text: "Buy milk" , plain: "A card is due" , link: "/card/k7" } ) ).toEqual( [] );
	await expect( owner.locator( "#bell-count" ) ).toHaveText( "1" );

	// The line below the bar leads to what brings it to the device.
	await owner.locator( "#notices" ).getByRole( "button" , { name: "What reaches me" } ).click();
	await button( owner , "Turn on" ).first().click();
	await expect( body( owner ) ).toContainText( "This device shows your notifications" );
	await expect( owner.locator( "#notices" ) ).toBeHidden();
	await button( owner , "Send me a test" ).click();
	const tried = await device.next( host );
	expect( tried.notification ).toMatchObject( { title: "Your host" , body: "This is a test. Notifications arrive here." } );
	expect( tried.settings ).toMatch( /Authorization: vapid t=[\w.-]+, ?k=[\w-]+/ );
	expect( tried.settings ).not.toContain( "This is a test" );

	// Whoever looks at the app sees it there. That can be changed.
	frame = await openApp( owner , host );
	await expect.poll( () => notify( frame , { title: "Seen" , tag: "seen" } ) ).toEqual( [] );
	await choices( owner , host );
	await body( owner ).getByLabel( "Nothing from an app while I am looking at it" ).click();
	frame = await openApp( owner , host );
	const card = { title: "Card due" , text: "Buy milk" , plain: "A card is due" , link: "/card/k7" };
	await expect.poll( () => notify( frame , card ) ).toEqual( [ "device" ] );
	const { notification , text , app_badge } = await device.next( host );
	expect( notification ).toMatchObject( { title: "Test: Card due" , body: "A card is due" } );
	expect( text ).not.toContain( "milk" );

	// The worker shows it, and a press on it opens the view.
	const worker = context.serviceWorkers()[ 0 ] ?? await context.waitForEvent( "serviceworker" );
	await worker.evaluate( ( text ) => self.dispatchEvent( new PushEvent( "push" , { data: text } ) ) , text );
	const shown = () => worker.evaluate( async () => ( await registration.getNotifications() ).map( ( { title , body } ) => ( { title , body } ) ) );
	await expect.poll( shown ).toEqual( [ { title: "Test: Card due" , body: "A card is due" } ] );
	const before = Number( app_badge );
	await worker.evaluate( async () => {
		const [ notification ] = await registration.getNotifications();
		self.dispatchEvent( new NotificationEvent( "notificationclick" , { notification } ) );
	});
	await owner.waitForURL( `${host.address}/test/card/k7` );
	await expect( owner.locator( "#bell-count" ) ).toHaveText( String( before - 1 ) );
	expect( await shown() ).toEqual( [] );

	// Whoever allows it hears what is in the doc.
	await choices( owner , host );
	await Promise.all( [
		owner.waitForResponse( ( answer ) => answer.url().includes( "/_host/sealed" ) ),
		body( owner ).getByLabel( "Apps may name what is in my docs" ).click(),
	]);
	await expect.poll( () => owner.evaluate( () => Firsts.of( "tells_names" , "here" ) ) ).toBe( true );
	frame = await openApp( owner , host );
	await expect.poll( () => owner.evaluate( () => Bell.tellsNames ) ).toBe( true );
	await notify( frame , card );
	expect( ( await device.next( host ) ).notification.body ).toBe( "Buy milk" );
});

test( "the list, and one that is not there any more" , async ( { owner , host } ) => {
	const frame = await openApp( owner , host );
	await notify( frame , { title: "Second" , text: "<b>words</b>" , link: "/two" } );
	await fromMenu( owner , "#bar-notices" );
	const row = body( owner ).getByRole( "button" , { name: "Test: Second" } );
	await expect( row ).toContainText( "<b>words</b>" );
	await expect( row ).toContainText( "Not read" );
	await row.click();
	await owner.waitForURL( `${host.address}/test/two` );
	await fromMenu( owner , "#bar-notices" );
	await expect( row ).not.toContainText( "Not read" );
	const all = button( owner , "Mark all as read" );
	await all.click();
	await expect( owner.locator( "#bell-count" ) ).toBeHidden();
	await owner.goto( `${host.address}/_host/notices/0b0e0d0c-0000-4000-8000-000000000000` );
	await expect( owner.locator( "#manage-said" ) ).toContainText( "not there any more" );
	expect( new URL( owner.url() ).pathname ).toBe( "/_host/notices" );
});

test( "what somebody chooses stays" , async ( { owner , host } ) => {
	await choices( owner , host );
	await body( owner ).getByLabel( "Only what is urgent at these times" ).check();
	await body( owner ).getByLabel( "From" , { exact: true } ).fill( "21:30" );
	await body( owner ).getByLabel( "From" , { exact: true } ).blur();
	await expect.poll( () => owner.evaluate( async () => ( await Transport.send( "notices.choices" ) ).quiet?.from ) ).toBe( "21:30" );
	await choices( owner , host );
	await expect( body( owner ).getByLabel( "From" , { exact: true } ) ).toHaveValue( "21:30" );
	await body( owner ).getByLabel( "Only what is urgent at these times" ).uncheck();
	await expect.poll( () => owner.evaluate( async () => ( await Transport.send( "notices.choices" ) ).quiet ) ).toBe( null );
});
