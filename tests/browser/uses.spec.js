// What the shell does for a page with the browser of a person: the camera, the microphone, where they
// are, the screen that stays on, and the whole screen.
import { breakCalls , expect , frameOf , mendCalls , test } from "./fixtures.js";
import { make , run } from "./share.js";
import { checkOf , SIZES } from "./fits.js";

const ARGS = [ "--use-fake-device-for-media-stream" , "--use-fake-ui-for-media-stream" ];
test.use( { launchOptions: { args: ARGS } , permissions: [ "geolocation" ] , geolocation: { latitude: 52.5 , longitude: 13.4 , accuracy: 5 } } );

// pressed calls the library from a button in the page, as a person does. What comes out is read later.
async function pressed( page , frame , work , ...values ) {
	await frame.evaluate( ( [ work , values ] ) => {
		document.getElementById( "try" )?.remove();
		const button = document.body.appendChild( Object.assign( document.createElement( "button" ) , { id: "try" , textContent: "Try" } ) );
		button.style.cssText = "position:fixed;top:0;left:0;width:120px;height:60px;z-index:9";
		// The page cannot make code out of a text later, so this is done here.
		const call = new Function( "values" , `return ( ${work} )( ...values )` );
		window.outcome = new Promise( ( resolve ) => {
			button.addEventListener( "click" , () => call( values ).then( ( result ) => resolve( result ?? null ) , ( error ) => resolve( error.code ?? String( error ) ) ) , { once: true } );
		});
	} , [ work.toString() , values ] );
	// Nobody presses twice within a fifth of a second in two places.
	await page.waitForTimeout( 300 );
	await frame.locator( "#try" ).click();
}
const outcome = ( frame ) => frame.evaluate( () => window.outcome );
// answer presses a button of the question. Without a question it says what came out instead.
const answer = ( page , name ) => Promise.race( [
	page.locator( "#ask" ).getByRole( "button" , { name , exact: true } ).click(),
	outcome( page.frames().find( ( frame ) => frame.parentFrame() === page.mainFrame() ) ).then( ( came ) => { if ( typeof came === "string" ) throw new Error( `no question: ${came}` ); } , () => {} ).then( () => new Promise( () => {} ) ),
]);
const panel = ( page ) => page.locator( "#panel" );
const within = ( page , name ) => panel( page ).getByRole( "button" , { name , exact: true } );
const isHeld = ( page ) => page.evaluate( () => document.querySelector( ".shell-capture-picture" )?.srcObject?.active ?? false );

async function opened( page , path = "/test" ) {
	await page.goto( path );
	return frameOf( page );
}

const photo = () => host.camera.photo().then( async ( file ) => {
	if ( !file ) return null;
	const { width , height } = await createImageBitmap( file );
	const bytes = new Uint8Array( await file.arrayBuffer() );
	return { name: file.name , type: file.type , width , height , hasPlace: new TextDecoder( "latin1" ).decode( bytes ).includes( "Exif" ) };
});

test( "a picture is taken, after a yes for this app alone" , async ( { owner } ) => {
	let frame = await opened( owner );
	await pressed( owner , frame , photo );
	await answer( owner , "Allow" );
	await expect( panel( owner ).getByRole( "heading" ) ).toContainText( "Test" );
	await within( owner , "Take the picture" ).click();
	await within( owner , "Take another" ).click();
	expect( await isHeld( owner ) ).toBe( true );
	await within( owner , "Take the picture" ).click();
	await within( owner , "Use it" ).click();
	expect( await outcome( frame ) ).toMatchObject( { name: "Picture.jpg" , type: "image/jpeg" , hasPlace: false , width: expect.any( Number ) } );
	// Nobody is asked twice, and closing it gives nothing.
	await pressed( owner , frame , photo );
	await within( owner , "Take the picture" ).waitFor();
	await owner.keyboard.press( "Escape" );
	expect( await outcome( frame ) ).toBe( null );

	// Another app at the same address has no yes of its own.
	frame = await opened( owner , "/notes" );
	await pressed( owner , frame , photo );
	await answer( owner , "Do not allow" );
	expect( await outcome( frame ) ).toBe( "refused" );
	await pressed( owner , frame , photo );
	expect( await outcome( frame ) ).toBe( "refused" );
	// My account lists both, and takes one back.
	await owner.goto( "/_host/account" );
	const rows = owner.locator( "#uses-list .shell-row" );
	await expect( rows ).toHaveCount( 2 );
	await rows.filter( { hasText: "Not allowed" } ).getByRole( "button" ).click();
	await expect( rows ).toHaveCount( 1 );
	frame = await opened( owner , "/notes" );
	await pressed( owner , frame , photo );
	await owner.locator( "#ask" ).getByRole( "button" , { name: "Allow" , exact: true } ).waitFor();
});

test( "a page that lists nothing gets nothing, and a script does not press" , async ( { owner } ) => {
	const all = () => Promise.all( [
		host.camera.photo() , host.camera.video() , host.camera.code() , host.sound.record() , host.place.once() , host.awake.on(),
		new Promise( ( _ , ended ) => { host.place.follow( () => {} , { ended } ); } ),
	].map( ( one ) => one.then( () => "done" , ( { code } ) => code ) ) );
	let frame = await opened( owner );
	await owner.evaluate( () => { Page.current.browser = []; } );
	await pressed( owner , frame , all );
	expect( new Set( await outcome( frame ) ) ).toEqual( new Set( [ "not_listed" ] ) );
	// The browser gives the frame nothing either.
	expect( await run( frame , () => navigator.mediaDevices.getUserMedia( { video: true } ).then( () => "got it" , ( { name } ) => name ) ) ).toMatch( /NotAllowedError|SecurityError/ );
	frame = await opened( owner );
	// What a test does in a page counts as a press for five seconds, so it waits in the page itself.
	await frame.evaluate( ( work ) => {
		const call = new Function( `return ( ${work} )()` );
		window.outcome = new Promise( ( resolve ) => { setTimeout( () => call().then( resolve ) , 6000 ); } );
	} , all.toString() );
	await owner.waitForTimeout( 7000 );
	const codes = await outcome( frame );
	expect( codes.filter( ( code ) => code !== "needs_press" ) ).toEqual( [ expect.stringMatching( /done|refused|not_supported/ ) ] );
	expect( await run( frame , () => navigator.mediaDevices.getUserMedia( { video: true } ).then( () => "got it" , ( { name } ) => name ) ) ).toMatch( /NotAllowedError|SecurityError/ );
});

test( "a recording goes to the host while it is made" , async ( { owner } ) => {
	test.setTimeout( 90_000 );
	const frame = await opened( owner );
	await make( frame , "film" );
	const record = () => host.sound.record( { collection: "cards" , doc: "film" , name: "sound.webm" } );
	await pressed( owner , frame , record );
	await answer( owner , "Allow" );
	await within( owner , "Start recording" ).click();
	await owner.waitForTimeout( 3000 );
	await within( owner , "Stop" ).click();
	const sound = await outcome( frame );
	expect( sound ).toMatchObject( { name: "sound.webm" , size: expect.any( Number ) } );
	await expect( panel( owner ) ).toBeHidden();
	const read = await run( frame , ( id ) => host.files.get( id ).then( async ( file ) => ( { size: file.blob.size , known: file.size } ) ) , sound.id );
	expect( read ).toEqual( { size: sound.size , known: sound.size } );

	// A long one goes in pieces before its end is known, also over a break.
	const long = await owner.evaluate( async () => {
		const part = new Blob( [ new Uint8Array( 1_000_000 ).map( ( _ , at ) => at % 251 ) ] );
		const growing = Files.grow( Page.current , { collection: "cards" , doc: "film" , name: "long.webm" , type: "video/webm" , most: 200_000_000 } , {} );
		const sent = [];
		const { ask } = Files;
		Files.ask = function( page , verb , ...rest ) { sent.push( verb ); return ask.call( this , page , verb , ...rest ); };
		for ( let at = 0; at < 10; at++ ) growing.push( part );
		while ( !sent.includes( "files.send" ) ) await new Promise( ( resolve ) => { setTimeout( resolve , 50 ); } );
		Object.assign( window , { growing } );
		delete Files.ask;
		Files.ask = ask;
		return sent.includes( "files.trim" );
	});
	expect( long ).toBe( false );
	await breakCalls( owner , "^files\\.(send|trim|finish)$" );
	const ends = owner.evaluate( () => window.growing.finish() );
	await owner.waitForTimeout( 1500 );
	await mendCalls( owner );
	const { id , size } = await ends;
	expect( size ).toBe( 10_000_000 );
	expect( await run( frame , ( id ) => host.files.get( id ).then( async ( file ) => new Uint8Array( await file.blob.arrayBuffer() ).every( ( byte , at ) => byte === at % 1_000_000 % 251 ) ) , id ) ).toBe( true );

	// A video of its own, with sound, given to the page.
	await pressed( owner , frame , () => host.camera.video().then( ( file ) => ( { type: file.type , size: file.size } ) ) );
	await answer( owner , "Allow" );
	await within( owner , "Start recording" ).click();
	await owner.waitForTimeout( 2000 );
	await within( owner , "Stop" ).click();
	expect( await outcome( frame ) ).toMatchObject( { type: expect.stringMatching( /^video\// ) , size: expect.any( Number ) } );
	// One that is closed leaves nothing at the host.
	await pressed( owner , frame , record );
	await within( owner , "Start recording" ).click();
	await owner.waitForTimeout( 1500 );
	await owner.keyboard.press( "Escape" );
	expect( await outcome( frame ) ).toBe( null );
	await expect.poll( () => run( frame , () => host.files.list( "cards" , "film" ).then( ( all ) => ( all.items ?? all ).length ) ) ).toBe( 2 );
});

test( "a place is given, followed and ended in the bar" , async ( { owner , context } ) => {
	const frame = await opened( owner );
	await pressed( owner , frame , () => host.place.once() );
	await answer( owner , "Allow" );
	expect( await outcome( frame ) ).toMatchObject( { latitude: 52.5 , longitude: 13.4 , accuracy: 5 } );
	await pressed( owner , frame , () => new Promise( ( resolve ) => {
		window.places = [];
		host.place.follow( ( place ) => window.places.push( place.latitude ) , { ended: ( error ) => resolve( error ? error.code : "ended" ) } );
	}));
	await answer( owner , "Allow" );
	await expect( owner.locator( "#bar-place" ) ).toBeVisible();
	await expect.poll( () => frame.evaluate( () => window.places.at( -1 ) ) ).toBe( 52.5 );
	await context.setGeolocation( { latitude: 53 , longitude: 13.4 } );
	await expect.poll( () => frame.evaluate( () => window.places.at( -1 ) ) ).toBe( 53 );
	// The bar stays, whatever the page hides.
	await owner.evaluate( () => Bar.hide( true ) );
	await expect( owner.locator( "#bar-place" ) ).toBeVisible();
	await owner.evaluate( () => Bar.hide( false ) );
	await owner.locator( "#bar-place" ).click();
	expect( await outcome( frame ) ).toBe( "ended" );
	await expect( owner.locator( "#bar-place" ) ).toBeHidden();
	// It ends with the page.
	await pressed( owner , frame , async () => { host.place.follow( () => {} ); } );
	await expect( owner.locator( "#bar-place" ) ).toBeVisible( { timeout: 12_000 } );
	await owner.evaluate( () => document.getElementById( "bar-home" ).click() );
	await expect.poll( () => owner.evaluate( () => Place.page === null ) ).toBe( true );
});

test( "the whole screen" , async ( { owner } ) => {
	const frame = await opened( owner );
	await pressed( owner , frame , () => host.fullScreen.on().then( ( { whole } ) => typeof whole ) );
	expect( await outcome( frame ) ).toBe( "boolean" );
	await expect( owner.locator( "#bar" ) ).toBeHidden();
	await run( frame , () => host.fullScreen.off() );
	await expect( owner.locator( "#bar" ) ).toBeVisible();
});

test( "a code is read" , async ( { owner } ) => {
	const frame = await opened( owner );
	// The made-up camera shows a code of the shell's own.
	await owner.evaluate( () => {
		const canvas = document.createElement( "canvas" );
		Object.assign( canvas , { width: 640 , height: 480 } );
		const code = qrcode( 0 , "M" );
		code.addData( "https://example.com/a?b=1" );
		code.make();
		const count = code.getModuleCount();
		const draw = () => {
			const context = canvas.getContext( "2d" );
			context.fillStyle = "#ffffff";
			context.fillRect( 0 , 0 , 640 , 480 );
			context.fillStyle = "#000000";
			for ( let row = 0; row < count; row++ ) for ( let column = 0; column < count; column++ ) if ( code.isDark( row , column ) ) context.fillRect( 120 + column * 10 , 60 + row * 10 , 10 , 10 );
		};
		draw();
		setInterval( draw , 100 );
		navigator.mediaDevices.getUserMedia = async () => canvas.captureStream( 10 );
	});
	await pressed( owner , frame , () => host.camera.code() );
	await answer( owner , "Allow" );
	expect( await outcome( frame ) ).toEqual( { text: "https://example.com/a?b=1" , kind: "qr_code" } );
	await expect( panel( owner ) ).toBeHidden();
	// A browser with no reader of its own gets ours, and says so if that does not come.
	await owner.evaluate( () => {
		delete window.BarcodeDetector;
		const { fetch } = window;
		window.fetch = ( address , ...more ) => String( address ).includes( "zxing_reader" ) ? Promise.reject( new TypeError( "gone" ) ) : fetch( address , ...more );
		window.mendReader = () => { window.fetch = fetch; };
	});
	await pressed( owner , frame , () => host.camera.code() );
	await panel( owner ).locator( ".text-danger" ).first().waitFor();
	await within( owner , "Close" ).click();
	expect( await outcome( frame ) ).toBe( "no_reader" );
	await owner.evaluate( () => window.mendReader() );
	await pressed( owner , frame , () => host.camera.code() );
	expect( await outcome( frame ) ).toEqual( { text: "https://example.com/a?b=1" , kind: "qr_code" } );
});

for ( const [ name , { touch , ...viewport } ] of Object.entries( SIZES ) ) {
	test.describe( `on ${name}` , () => {
		test.use( { viewport , hasTouch: touch , isMobile: touch } );

		test( "every panel fits" , async ( { owner } , info ) => {
			test.slow();
			const frame = await opened( owner );
			await owner.evaluate( () => {
				const all = Uses.read();
				all[ Uses.keyOf( Page.current ) ] = { app: Page.current.app.name , said: { camera: true , microphone: true } };
				Uses.write( all );
			});
			const check = checkOf( owner , info , touch );
			for ( const [ what , work ] of Object.entries( { photo: () => host.camera.photo() , video: () => host.camera.video() , sound: () => host.sound.record() } ) ) {
				await pressed( owner , frame , work );
				await panel( owner ).locator( ".btn-primary" ).waitFor();
				await check( what );
				await within( owner , "Close" ).click();
				expect( await outcome( frame ) ).toBe( null );
			}
		});
	});
}
