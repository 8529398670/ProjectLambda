// Setup, in four parts: the names, the recovery key, a passkey, and the keys that open
// backups. The first two are saved together, so a browser that closes before that starts
// again. The last one is asked for until it is done, in whichever browser.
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
		document.getElementById( "setup-import" ).addEventListener( "click" , () => this.showImport() );
		document.getElementById( "passkey-later" ).addEventListener( "click" , () => location.replace( "/" ) );
	},

	show() {
		document.getElementById( "setup-instance" ).value = Text.get( "setup.instance_default" );
		Screen.show( "setup" );
		document.getElementById( "setup-name" ).focus();
	},

	// showImport is for an owner who has an export of another host. This one gets the accounts
	// from it, and the owner signs in again with the recovery key.
	showImport() {
		const box = document.getElementById( "take-over-body" );
		const work = ( one ) => [ Build.card( "" , Imports.about( one ) , Build.line( Text.get( "setup.take_over" ) , "" ) , Build.buttons( Build.button( Text.get( "setup.button" ) , async () => {
			await Transport.send( "imports.take_over" , { id: one.id } );
			location.replace( "/" );
		} , "btn-primary" ) ) ) ];
		box.replaceChildren( Imports.picker( box , ( file ) => Imports.take( box , file , { work } ) ) );
		Screen.show( "take-over" );
	},

	showRecovery() {
		this.recovery ??= Crypt.random( 32 );
		Recovery.show( this.recovery , () => this.finish() );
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

	// startOver is for an owner who lost every way in. The accounts get keys that go on from
	// `key_number`, and what only the old ones open is in the trash.
	startOver( { key_number , accounts } ) {
		document.getElementById( "bar" ).hidden = true;
		this.recovery ??= Crypt.random( 32 );
		Recovery.show( this.recovery , async () => {
			this.owner ??= await Owner.prepare( this.recovery , key_number , accounts );
			try {
				await Transport.send( "owner.save" , this.owner );
			} catch ( error ) {
				// It was saved before, and only the answer was lost. Then there is a list to follow.
				if ( error.code !== "changed" ) throw error;
			}
			if ( !Passkey.isPossible() ) return location.replace( "/" );
			Screen.show( "passkey" );
			Passkey.show( document.getElementById( "passkey-setup" ) , () => location.replace( "/" ) );
		} , { startsOver: true } );
	},

	// showKeys waits for the code of the keys that open backups. The host never sees them, so
	// the owner makes them on its machine.
	showKeys() {
		document.getElementById( "bar" ).hidden = true;
		document.getElementById( "keys-code" ).replaceChildren( BackupList.code( () => location.replace( "/" ) ) );
		Screen.show( "keys" );
	},
};
