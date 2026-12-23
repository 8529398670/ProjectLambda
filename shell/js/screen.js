// What is on the screen: one section at a time, and a line for what went wrong.
const Screen = {
	single: [ "not-set-up" , "signed-out" , "sign-in" , "setup" , "recovery" , "passkey" , "pass" , "nothing" ],

	// show puts one section on the screen and hides the others. There is none for
	// page, which has the whole screen below the bar.
	show( name ) {
		this.clear();
		for ( const section of document.querySelectorAll( "main > section" ) ) section.hidden = section.id !== "screen-" + name;
		document.title = Text.get( "host.name" );
		document.getElementById( "main" ).classList.toggle( "is-single" , this.single.includes( name ) );
	},

	problem( text ) {
		const box = document.getElementById( "problem" );
		box.textContent = text;
		box.hidden = false;
	},

	clear() {
		document.getElementById( "problem" ).hidden = true;
	},

	// explain shows an error. The host's own message is one plain sentence.
	explain( error ) {
		if ( !( error instanceof HostError ) ) console.error( error );
		this.problem( Text.get( "errors." + error.code ) || ( error instanceof HostError && error.message ) || Text.get( "errors.unreachable" ) );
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

	// busy keeps a button from being pressed twice while work runs.
	async busy( button , work ) {
		if ( button.disabled ) return;
		button.disabled = true;
		this.clear();
		try { await work(); } catch ( error ) { this.explain( error ); } finally { button.disabled = false; }
	},
};
