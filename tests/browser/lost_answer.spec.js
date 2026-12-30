// Joining and setting up when an answer is lost, or another tab was faster.
import { another , expect , invite , startSetup , test , typeKey } from "./fixtures.js";
test.use( { isAlone: "lost_answer" } );
test.setTimeout( 100_000 );
for ( const way of [ "answer" , "room" , "commit" ] ) test( `joining goes on after a lost ${way}` , async ( { owner , browser , host } ) => {
	const link = await invite( owner , host );
	await another( browser , async ( page ) => {
		await page.goto( link );
		await page.locator( "#join-name" ).fill( `Lea ${way}` );
		await page.evaluate( ( way ) => {
			let left = 1;
			if ( way === "answer" ) {
				const { send } = Transport;
				Transport.send = async function( verb , ...more ) {
					const answer = await send.call( this , verb , ...more );
					if ( verb === "invites.join" && left-- > 0 ) throw new HostError( 0 , { code: "unreachable" , message: "The answer was lost." , source: "browser" } );
					return answer;
				};
			} else if ( way === "commit" ) {
				const { put } = IDBObjectStore.prototype;
				IDBObjectStore.prototype.put = function( value , place ) {
					const asked = put.call( this , value , place );
					if ( place === "current" && left-- > 0 ) asked.addEventListener( "success" , () => this.transaction.abort() );
					return asked;
				};
			} else {
				const { keepAlone } = Device;
				Device.keepAlone = function( ...how ) {
					if ( left-- > 0 ) throw new DOMException( "no room" , "QuotaExceededError" );
					return keepAlone.apply( this , how );
				};
			}
		} , way );
		await page.locator( "#join-form button" ).click();
		await expect( page.locator( "#problem" ) ).not.toBeEmpty();
		await page.locator( "#join-form button" ).click();
		await page.locator( "#screen-recovery" ).waitFor();
		expect( await page.evaluate( () => Owner.isOpen ) ).toBe( true );
	});
	const names = await owner.evaluate( async () => {
		const { items: [ { instance } ] } = await Transport.send( "accounts.list" );
		return ( await Transport.send( "members.list" , { instance: instance.id } ) ).items.map( ( { name } ) => name );
	});
	expect( names.filter( ( name ) => name === `Lea ${way}` ) ).toHaveLength( 1 );
});

for ( const isThere of [ true , false ] ) test( `a name and a PIN stay as they were sent, and coming back takes no keys away: ${isThere ? "the answer" : "the request"} was lost` , async ( { owner , browser , host } ) => {
	const link = await invite( owner , host , "user" , { places: 5 } );
	const name = `Pia ${isThere}`;
	await another( browser , async ( page ) => {
		await page.goto( link );
		await page.locator( "#join-name" ).fill( name );
		await page.locator( "#join-pin" ).fill( "482915" );
		await page.evaluate( ( isThere ) => {
			let left = 1;
			const { send } = Transport;
			Transport.send = async function( verb , ...more ) {
				const isLost = verb === "invites.join" && left-- > 0;
				const answer = isLost && !isThere ? null : await send.call( this , verb , ...more );
				if ( isLost ) throw new HostError( 0 , { code: "unreachable" , message: "It was lost." , source: "browser" } );
				return answer;
			};
		} , isThere );
		await page.locator( "#join-form button" ).click();
		await expect( page.locator( "#problem" ) ).not.toBeEmpty();
		for ( const id of [ "name" , "pin" ] ) await expect( page.locator( `#join-${id}` ) ).toHaveJSProperty( "readOnly" , true );
		await page.evaluate( () => { document.getElementById( "join-return" ).open = true; } );
		for ( let at = 0; at < 2; at++ ) {
			await page.locator( "#return-name" ).fill( name );
			await page.locator( "#return-pin" ).fill( "482916" );
			await page.locator( "#return-form button" ).click();
			await expect( page.locator( "#return-pin" ) ).toHaveValue( "" );
			await expect( page.locator( "#return-form button" ) ).toBeEnabled();
		}
		await page.locator( "#join-form button" ).click();
		await page.locator( "#screen-recovery" ).waitFor();
		expect( await page.evaluate( () => Transport.me().then( ( me ) => me.name ) ) ).toBe( name );
	});
	await another( browser , async ( page ) => {
		await page.goto( link );
		await page.locator( "#join-name" ).waitFor();
		await page.evaluate( () => { document.getElementById( "join-return" ).open = true; } );
		await page.locator( "#return-name" ).fill( name );
		await page.locator( "#return-pin" ).fill( "482915" );
		await page.locator( "#return-form button" ).click();
		await expect( page.locator( "#bar-name" ) ).toHaveText( name );
	});
});

test( "of two setups at once only the recovery key of the first counts" , async ( { page , browser , fresh } ) => {
	await startSetup( page , fresh );
	const first = await page.evaluate( () => Recovery.shown );
	const second = await page.context().newPage();
	await second.goto( fresh.address );
	await second.locator( "#setup-name" ).fill( "Sam" );
	await second.locator( "#setup-form button" ).click();
	await second.locator( "#recovery-saved" ).waitFor();
	await page.locator( "#recovery-saved" ).click();
	await page.locator( "#passkey-later" ).waitFor();
	await second.locator( "#recovery-saved" ).click();
	await expect( second.locator( "#problem" ) ).toContainText( "opens nothing" );
	await page.reload();
	await page.locator( "#keys-code input" ).fill( await fresh.saveKeys() );
	await page.locator( "#keys-code button" ).click();
	await expect.poll( () => page.evaluate( () => Owner.open().then( () => Owner.isOpen , () => false ) ).catch( () => false ) ).toBe( true );
	await another( browser , async ( device ) => {
		await typeKey( device , fresh.address , first );
		await expect.poll( () => device.evaluate( () => Owner.isOpen ).catch( () => false ) ).toBe( true );
	});
});

test( "another invite opened in the same tab is the one that counts" , async ( { owner , browser , host } ) => {
	const [ first , second ] = [ await invite( owner , host , "viewer" ) , await invite( owner , host , "user" ) ];
	await another( browser , async ( page ) => {
		await page.goto( first );
		await page.locator( "#join-name" ).waitFor();
		const looked = await page.evaluate( () => Joining.link.invite );
		await page.goto( second );
		// The page loads anew meanwhile, and then there is nothing to ask.
		const now = () => page.evaluate( () => Joining.link?.invite ).catch( () => looked );
		await expect.poll( async () => await now() ?? looked ).not.toBe( looked );
		expect( page.url() ).not.toContain( "#" );
		await page.locator( "#join-name" ).fill( "Bo" );
		await page.locator( "#join-form button" ).click();
		await page.locator( "#screen-recovery" ).waitFor();
		const { items } = await page.evaluate( () => Transport.send( "accounts.list" ) );
		expect( items.map( ( { role } ) => role ) ).toEqual( [ "user" ] );
	});
});

test( "joining goes on after a lost answer when the same invite is opened again" , async ( { owner , browser , host } ) => {
	const link = await invite( owner , host );
	await another( browser , async ( page ) => {
		await page.goto( link );
		await page.locator( "#join-name" ).fill( "Lou" );
		await page.evaluate( () => {
			let left = 1;
			const { send } = Transport;
			Transport.send = async function( verb , ...more ) {
				const answer = await send.call( this , verb , ...more );
				if ( verb === "invites.join" && left-- > 0 ) throw new HostError( 0 , { code: "unreachable" , message: "It was lost." , source: "browser" } );
				return answer;
			};
		});
		await page.locator( "#join-form button" ).click();
		await expect( page.locator( "#problem" ) ).not.toBeEmpty();
		const name = page.locator( "#join-name" );
		await page.goto( link );
		await expect.poll( () => page.evaluate( () => location.hash ) ).toBe( "" );
		await expect( name ).toHaveJSProperty( "readOnly" , true );
		await expect( name ).toHaveValue( "Lou" );
		await page.locator( "#join-form button" ).click();
		await page.locator( "#screen-recovery" ).waitFor();
		expect( await page.evaluate( () => Owner.isOpen ) ).toBe( true );
	});
});

for ( const from of [ "recovery" , "passkey" ] ) test( `two people who join in one tab get a recovery key each: from the screen of the ${from}` , async ( { owner , browser , host } ) => {
	const [ first , second ] = [ await invite( owner , host ) , await invite( owner , host ) ];
	await another( browser , async ( page ) => {
		const join = async ( link , name ) => {
			await page.goto( link );
			await page.locator( "#screen-join" ).waitFor();
			await page.locator( "#join-name" ).fill( name );
			await page.locator( "#join-form button" ).click();
			await page.locator( "#screen-recovery" ).waitFor();
			return page.evaluate( () => Recovery.shown );
		};
		const save = async () => {
			await page.locator( "#recovery-saved" ).click();
			await page.locator( "#passkey-later" ).waitFor();
		};
		const keys = [ await join( first , `Ann ${from}` ) ];
		if ( from === "passkey" ) await save();
		keys.push( await join( second , `Ben ${from}` ) );
		expect( keys[ 1 ] ).not.toBe( keys[ 0 ] );
		await save();
		await another( browser , async ( device ) => {
			await typeKey( device , host.address , keys[ 1 ] );
			await expect( device.locator( "#bar-name" ) ).toHaveText( `Ben ${from}` );
		});
		if ( from === "passkey" ) await another( browser , async ( device ) => {
			await typeKey( device , host.address , keys[ 0 ] );
			await expect( device.locator( "#bar-name" ) ).toHaveText( `Ann ${from}` );
		});
	});
});

test( "a second link can be used while the first waits for a code" , async ( { browser , host } ) => {
	const [ first , second ] = [ await host.link() , await host.link() ];
	await another( browser , async ( page ) => {
		await page.goto( first );
		await page.locator( "#sign-in-button" ).waitFor();
		await page.evaluate( () => {
			const { send } = Transport;
			let left = 1;
			Transport.send = async function( verb , ...more ) {
				if ( verb === "links.use" && left-- > 0 ) throw new HostError( 401 , { code: "second_needed" , message: "A code." , source: "host" , details: { codes: true , passkey: false } } );
				return send.call( this , verb , ...more );
			};
		});
		await page.locator( "#sign-in-button" ).click();
		await page.locator( "#code-value" ).waitFor();
		await page.goto( second );
		await page.locator( "#screen-sign-in" ).waitFor();
		await page.locator( "#sign-in-button" ).click();
		await page.locator( ".shell-app" ).first().waitFor();
		expect( await page.evaluate( () => Device.saved( "current" ).then( Boolean ) ) ).toBe( true );
	});
});
