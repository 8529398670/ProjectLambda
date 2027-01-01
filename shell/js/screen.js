// What is on the screen: one section at a time, and a line for what went wrong.
const Screen = {
	single: [ "not-set-up" , "signed-out" , "sign-in" , "code" , "second" , "setup" , "take-over" , "recovery" , "passkey" , "keys" , "pass" , "nothing" , "closed" , "link" , "removed" ],

	// show puts one section on the screen and hides the others. There is none for
	// page, which has the whole screen below the bar.
	show( name ) {
		this.clear();
		for ( const section of document.querySelectorAll( "main > section" ) ) section.hidden = section.id !== "screen-" + name;
		document.getElementById( "nothing-ask" ).hidden = true;
		document.title = Text.get( "host.name" );
		document.getElementById( "main" ).classList.toggle( "is-single" , this.single.includes( name ) );
	},

	problem( text ) {
		const box = document.getElementById( "problem" );
		box.textContent = text;
		box.hidden = false;
	},

	clear() {
		for ( const id of [ "problem" , "again" ] ) document.getElementById( id ).hidden = true;
	},

	explain( error ) {
		this.problem( this.sayingOf( error ) );
	},

	// failed explains why a whole screen is not there, with a button to open it again.
	failed( error ) {
		this.explain( error );
		document.getElementById( "again" ).hidden = false;
	},

	// sayingOf gives what to say about an error. The host's own message is one plain sentence.
	sayingOf( error ) {
		if ( !( error instanceof HostError ) ) console.error( error );
		return Text.get( "errors." + error.code ) || ( error instanceof HostError && error.message ) || Text.get( "errors.unreachable" );
	},

	// announce lets a screen reader say something that changed elsewhere on the screen.
	announce( text ) {
		const said = document.getElementById( "announced" );
		said.textContent = "";
		// The same text a second time is said again only if it was gone in between.
		setTimeout( () => { said.textContent = text; } , 50 );
	},

	// copy puts a text on the clipboard and says so on the button.
	async copy( button , text , shown ) {
		try {
			await navigator.clipboard.writeText( text );
		} catch {
			// The browser does not allow it here, so the text is at least selected.
			if ( shown.select ) {
				shown.focus();
				shown.select();
			} else {
				getSelection().selectAllChildren( shown );
			}
			return;
		}
		button.textContent = Text.get( "account.copied" );
		setTimeout( () => { button.textContent = Text.get( "account.copy" ); } , 2000 );
	},

	// Where somebody else can lead a person, at a time of their choosing, to a button that lets
	// something in or signs in.
	OPEN: new Set( [ "/_host/sign-in" , "/_host/join" , "/_host/allow" , "/_host/services" ] ),
	isResting: false,
	resting: 0,

	start() {
		const main = document.getElementById( "main" );
		const isOpen = () => this.OPEN.has( location.pathname );
		// A window that was behind another one can come forward under a press too.
		const again = () => { if ( isOpen() && !document.hidden ) this.rest(); };
		for ( const name of [ "focus" , "pageshow" ] ) addEventListener( name , ( event ) => { if ( event.target === window || event.target === document ) again(); } );
		document.addEventListener( "visibilitychange" , again );
		// Enter in a field presses a button as well.
		main.addEventListener( "submit" , ( event ) => {
			if ( !this.isResting || !isOpen() ) return;
			event.preventDefault();
			event.stopPropagation();
		} , true );
		// Also with Enter or the space bar, which press a button by a click.
		document.addEventListener( "click" , ( event ) => {
			if ( !event.target.closest?.( "button[data-rests]" ) ) return;
			event.preventDefault();
			event.stopPropagation();
		} , true );
		main.addEventListener( "keydown" , ( event ) => { if ( event.key === "Enter" && event.repeat && isOpen() ) event.preventDefault(); } , true );
	},

	// rest keeps the buttons from doing anything at first, as in a question. The press can be
	// meant for what was there before. Those that open an app do no harm, as the links beside them.
	rest( place = document.getElementById( "main" ) ) {
		const buttons = [ ...place.querySelectorAll( "button:not( #home-apps button )" ) ];
		// They can still have the focus, so that nobody at the keyboard loses the place.
		for ( const button of buttons ) {
			button.dataset.rests = "";
			button.setAttribute( "aria-disabled" , "true" );
		}
		const turn = ++this.resting;
		this.isResting = true;
		// In Safari a window in front has no focus once the page of an app that had it is gone. It would get
		// it with the first press, which would then count as one that brought the window forward. This does
		// nothing in a window that is behind another one.
		if ( !document.hasFocus() ) window.focus();
		setTimeout( () => {
			// One that rests again since then goes on resting.
			if ( turn !== this.resting ) return;
			this.isResting = false;
			for ( const button of document.querySelectorAll( "button[data-rests]" ) ) {
				delete button.dataset.rests;
				button.removeAttribute( "aria-disabled" );
			}
		} , Ask.REST );
	},

	// busy keeps a button from being pressed twice while work runs.
	async busy( button , work ) {
		if ( button.disabled ) return;
		button.disabled = true;
		this.clear();
		try { await work(); } catch ( error ) { this.explain( error ); } finally { button.disabled = false; }
	},
};
