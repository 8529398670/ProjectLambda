// Setup, in three parts: the names, the recovery key and a passkey. Everything is
// saved together after the second one, so a browser that closes before that starts
// again.
const Setup = {
	// They stay the same for as long as this is open, because the recovery key may be
	// on paper already.
	recovery: null,
	owner: null,

	start() {
		document.getElementById( "setup-form" ).addEventListener( "submit" , ( event ) => {
			event.preventDefault();
			Screen.busy( event.target.querySelector( "button" ) , () => this.showRecovery() );
		} );
		document.getElementById( "recovery-saved" ).addEventListener( "click" , ( event ) => Screen.busy( event.target , () => this.finish() ) );
		document.getElementById( "passkey-later" ).addEventListener( "click" , () => location.replace( "/" ) );
	},

	show() {
		document.getElementById( "setup-instance" ).value = Text.get( "setup.instance_default" );
		Screen.show( "setup" );
		document.getElementById( "setup-name" ).focus();
	},

	showRecovery() {
		this.recovery ??= Crypt.random( 32 );
		Recovery.show( this.recovery );
		Screen.show( "recovery" );
	},

	async finish() {
		const name = document.getElementById( "setup-name" );
		const instance = document.getElementById( "setup-instance" );
		this.owner ??= await Owner.prepare( this.recovery );
		try {
			await Transport.send( "setup.finish" , { name: name.value , instance: instance.value , owner: this.owner } );
		} catch ( error ) {
			// It was finished before, and only the answer was lost.
			if ( error.code === "not_allowed" ) return location.replace( "/" );
			const field = { name , instance }[ error.details?.field ];
			if ( field ) {
				Screen.show( "setup" );
				field.focus();
			}
			throw error;
		}
		if ( !Passkey.isPossible() ) return location.replace( "/" );
		Screen.show( "passkey" );
		Passkey.show( document.getElementById( "passkey-setup" ) , () => location.replace( "/" ) );
	},
};
