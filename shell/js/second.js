// The second thing that somebody shows to sign in: a code of an app or a passkey. This asks for a
// code when the host wants one, and has the cards of My account for codes, a password and a PIN.
const Second = {
	// What waits for a code.
	waiting: null,

	start() {
		document.getElementById( "code-form" ).addEventListener( "submit" , ( event ) => {
			event.preventDefault();
			Screen.busy( event.target.querySelector( "button" ) , () => this.press() );
		});
		const passkey = document.getElementById( "code-passkey" );
		passkey.addEventListener( "click" , () => Screen.busy( passkey , () => SignIn.usePasskey() ) );
		document.getElementById( "code-back" ).addEventListener( "click" , () => this.leave() );
	},

	// Signing in.

	// send does what signs somebody in, and asks for a code if the host wants one too. Nothing is
	// used up until the code is right. It gives null if the person went back.
	async send( verb , input ) {
		try {
			return await Transport.send( verb , input );
		} catch ( error ) {
			if ( error.code !== "second_needed" ) throw error;
			return this.ask( verb , input , error.details );
		}
	},

	ask( verb , input , { codes , passkey } ) {
		const field = document.getElementById( "code-value" );
		field.value = "";
		document.getElementById( "code-body" ).textContent = Text.get( codes ? "second.ask" : "second.ask_passkey" );
		document.getElementById( "code-form" ).hidden = !codes;
		document.getElementById( "code-passkey" ).hidden = !passkey || !Passkey.isPossible() || Shell.main !== "";
		Screen.show( "code" );
		if ( codes ) field.focus();
		return new Promise( ( resolve , reject ) => { this.waiting = { verb , input , resolve , reject }; } );
	},

	async press() {
		const { verb , input , resolve , reject } = this.waiting;
		const field = document.getElementById( "code-value" );
		try {
			// A passkey that was tried in between has left keys of its own.
			const device = input.device && await Device.make();
			resolve( await Transport.send( verb , { ...input , ...device && { device } , code: field.value } ) );
		} catch ( error ) {
			// What the code was for is gone, such as a link that ended.
			if ( error.code === "not_found" ) return reject( error );
			field.value = "";
			field.focus();
			throw error;
		}
	},

	leave() {
		this.forget();
		return SignIn.showSignedOut();
	},

	// forget ends the wait for a code. Until then the button that began it stays disabled.
	forget() {
		this.waiting?.resolve( null );
		this.waiting = null;
	},

	// Setting it up.

	// require is for somebody who has to have a second way before anything else opens.
	async require() {
		await Owner.open().catch( ( error ) => console.error( error ) );
		const look = await Transport.send( "second.look" );
		document.getElementById( "second-codes" ).replaceChildren( this.codes( look , () => Shell.open() ) );
		const passkey = document.getElementById( "second-passkey" );
		passkey.hidden = !Passkey.isPossible();
		if ( !passkey.hidden ) Passkey.show( passkey , () => Shell.open() );
		Screen.show( "second" );
	},

	// showAccount puts the cards in My account.
	showAccount( look ) {
		const again = async () => {
			// Without the last one that counted, nothing else opens.
			const now = await Transport.send( "second.look" );
			if ( now.is_missing ) return Shell.open();
			this.showAccount( now );
		};
		const cards = [
			this.codes( look , again ),
			( look.passwords || look.password ) && this.password( look , again ),
			( look.can_have_pin || look.pin ) && this.pin( look , again ),
		];
		document.getElementById( "account-second" ).replaceChildren( ...cards.filter( Boolean ) );
	},

	waits( { waits } ) {
		return waits && Build.line( Text.get( "second.waits" , { count: Math.ceil( waits / 60 ) } ) , "alert alert-warning" );
	},

	codeField( label ) {
		const field = Object.assign( Build.input() , { required: true , maxLength: 40 , autocomplete: "one-time-code" } );
		return { field , row: Build.field( label , field ) };
	},

	codes( look , again ) {
		const inside = Build.make( "div" );
		if ( look.codes ) this.showOn( inside , look , again ); else this.showOff( inside , again );
		return Build.card( Text.get( "second.heading" ) , this.waits( look ) , inside );
	},

	showOff( inside , again ) {
		const begin = Build.button( Text.get( "second.begin" ) , async () => {
			const { secret } = await Transport.send( "second.begin" );
			this.showSecret( inside , secret , again );
		} , "btn-primary" );
		inside.replaceChildren( Build.line( Text.get( "second.body" ) , "mb-3" ) , begin );
	},

	showSecret( inside , secret , again ) {
		const canvas = Build.make( "canvas" , "shell-qr" );
		canvas.setAttribute( "role" , "img" );
		canvas.setAttribute( "aria-label" , Text.get( "second.qr" ) );
		Qr.draw( canvas , this.address( secret ) );
		const shown = Build.make( "p" , "shell-key" , ...secret.match( /.{1,4}/g ).map( ( group ) => Build.make( "span" , "" , group ) ) );
		shown.id = "second-secret";
		const copy = Build.button( Text.get( "account.copy" ) , () => Screen.copy( copy , secret , shown ) );
		const { field , row } = this.codeField( Text.get( "second.first_code" ) );
		field.inputMode = "numeric";
		inside.replaceChildren(
			Build.line( Text.get( "second.scan" ) , "" ),
			canvas,
			Build.line( Text.get( "second.type" ) , "" ),
			shown,
			Build.buttons( copy ),
			this.form( row , "second.finish" , async () => {
				const { codes } = await Transport.send( "second.finish" , { code: field.value } );
				this.showEmergency( inside , codes , again );
			}),
		);
	},

	// address is what the code to scan says, as every app for codes reads it.
	address( secret ) {
		const [ issuer , name ] = [ Text.get( "host.name" ) , location.hostname ].map( encodeURIComponent );
		return `otpauth://totp/${issuer}:${name}?secret=${secret}&issuer=${issuer}`;
	},

	// form is a form without a card of its own.
	form( row , label , work ) {
		const button = Build.make( "button" , "btn btn-primary" , Text.get( label ) );
		const form = Build.make( "form" , "mt-3" , row , button );
		form.addEventListener( "submit" , ( event ) => {
			event.preventDefault();
			Screen.busy( button , work );
		});
		return form;
	},

	// showEmergency shows the emergency codes. The host keeps only their hashes, so this is the
	// one time.
	showEmergency( inside , codes , again ) {
		const list = Build.make( "ul" , "shell-codes" , ...codes.map( ( code ) => Build.make( "li" , "" , code ) ) );
		const text = codes.join( "\n" );
		const copy = Build.button( Text.get( "account.copy" ) , () => Screen.copy( copy , text , list ) );
		const about = Text.get( "second.emergency" );
		const save = Build.button( Text.get( "recovery.save" ) , () => Dialogs.download( new Blob( [ [ about , location.origin , text ].join( "\n\n" ) + "\n" ] , { type: "text/plain" } ) , "emergency-codes.txt" ) );
		inside.replaceChildren( Build.line( about , "" ) , list , Build.buttons( copy , save , Build.button( Text.get( "recovery.saved" ) , again , "btn-primary" ) ) );
	},

	showOn( inside , { codes: { since , left } } , again ) {
		const { field , row } = this.codeField( Text.get( "second.code" ) );
		const lines = [ Text.get( "second.since" , { time: Build.time( since ) } ) , Text.get( left > 0 ? "second.left" : "second.none_left" , { count: left } ) ];
		const form = this.form( row , "second.new_codes" , async () => {
			const { codes } = await Transport.send( "second.new_codes" , { code: field.value } );
			this.showEmergency( inside , codes , again );
		});
		form.querySelector( "button" ).className = "btn btn-outline-secondary";
		form.append( " " , Build.button( Text.get( "second.end" ) , async () => {
			if ( !field.reportValidity() ) return;
			await Transport.send( "second.end" , { code: field.value } );
			await again();
		} , "btn-outline-danger" ) );
		inside.replaceChildren( ...lines.map( ( line ) => Build.line( line , "" ) ) , form );
	},

	password( { passwords , password } , again ) {
		const name = Object.assign( Build.input( password?.name ?? document.getElementById( "bar-name" ).textContent ) , { maxLength: 80 , required: true , autocomplete: "username" } );
		const secret = Object.assign( Build.input( "" , "password" ) , { minLength: 12 , maxLength: 200 , required: true , autocomplete: "new-password" } );
		return Build.card( Text.get( "password.heading" ),
			Build.line( Text.get( password ? "password.is_on" : "password.body" , { time: password && Build.time( password.at ) } ) , "" ),
			!passwords && Build.line( Text.get( "password.not_here" ) , "" ),
			passwords && this.form( Build.make( "div" , "" , Build.field( Text.get( "password.name" ) , name ) , Build.field( Text.get( "password.new" ) , secret , Text.get( "password.help" ) ) ) , "editor.save" , async () => {
				await Transport.send( "passwords.set" , { name: name.value , password: secret.value } );
				await again();
			}),
			password && Build.buttons( Devices.button( "password.remove" , async () => {
				await Transport.send( "passwords.remove" );
				await again();
			})),
		);
	},

	pinField() {
		return Object.assign( Build.input( "" , "password" ) , { inputMode: "numeric" , pattern: "[0-9]{6}" , maxLength: 6 , required: true } );
	},

	pin( { can_have_pin , pin } , again ) {
		const field = this.pinField();
		return Build.card( Text.get( "pin.heading" ),
			Build.line( Text.get( pin ? "pin.is_on" : "pin.body" , { time: pin && Build.time( pin.at ) } ) , "" ),
			can_have_pin && this.form( Build.field( Text.get( "pin.new" ) , field , Text.get( "pin.help" ) ) , "editor.save" , async () => {
				await Transport.send( "pins.set" , { pin: field.value } );
				await again();
			}),
			pin && Build.buttons( Devices.button( "pin.remove" , async () => {
				await Transport.send( "pins.remove" );
				await again();
			})),
		);
	},

	// ofMember is what an admin sees of somebody else's, with what helps.
	ofMember( { id , second } ) {
		const place = Build.make( "div" );
		const draw = ( { codes , passkeys , is_locked } ) => {
			const lines = [ Text.get( codes ? "person.codes_on" : "person.codes_off" ) , Text.get( "person.passkeys" , { count: passkeys } ) , is_locked && Text.get( "person.locked" ) ];
			const button = ( text , verb , said ) => Devices.button( text , async () => {
				await Transport.send( verb , { account: id } );
				draw( ( await Transport.send( "everyone.look" , { account: id } ) ).second );
				Manage.tell( Text.get( said ) );
			});
			place.replaceChildren(
				...lines.filter( Boolean ).map( ( line ) => Build.line( line , "" ) ),
				Build.buttons( ( codes || passkeys > 0 ) && button( "person.reset_second" , "members.reset_second" , "person.was_reset" ) , is_locked && button( "person.unlock" , "members.unlock" , "person.was_unlocked" ) ),
				Build.line( Text.get( "person.second_help" ) , "small text-body-secondary mt-2" ),
			);
		};
		draw( second );
		return Build.card( Text.get( "person.second" ) , place );
	},
};
