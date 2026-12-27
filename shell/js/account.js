// My account.
const Account = {
	// The apps with an address of their own.
	apps: [],

	start() {
		const link = document.getElementById( "device-link" );
		document.getElementById( "device-button" ).addEventListener( "click" , ( event ) => Screen.busy( event.target , () => this.makeLink( event.target ) ) );
		document.getElementById( "device-copy" ).addEventListener( "click" , ( event ) => Screen.copy( event.target , link.value , link ) );
		Devices.start();
		document.getElementById( "account-recovery-button" ).addEventListener( "click" , () => Devices.replaceRecovery() );
		// What is shown is for the choice before.
		document.getElementById( "device-opens" ).addEventListener( "change" , () => { document.getElementById( "device-result" ).hidden = true; } );
		link.addEventListener( "focus" , () => link.select() );
		document.getElementById( "sign-out-button" ).addEventListener( "click" , ( event ) => Screen.busy( event.target , async () => {
			if ( !await Waiting.canLeave() ) return;
			await Owner.signOut();
			location.replace( "/" );
		}));
	},

	async makeLink( button ) {
		await Owner.open();
		// Another device may have made a new secret since this was opened.
		if ( Owner.isOpen ) await Owner.catchUp();
		const { value } = document.getElementById( "device-opens" );
		const app = this.apps.find( ( { id } ) => id === value );
		// Only a browser that can open docs can pass that on. The link's own key is added
		// here, and the host never sees it.
		const docs = !Owner.isOpen ? null : app ? await this.forAppLink( app ) : Owner.forLink();
		const made = await ( app
			? Transport.send( "session.new_app_link" , { address: app.address , ...docs?.input } )
			: Transport.send( "session.new_link" , docs?.input ) );
		const link = SignIn.write( app ? app.address : location.origin , made.link , docs?.key );
		document.getElementById( "device-link" ).value = link;
		const canvas = document.getElementById( "device-qr" );
		canvas.setAttribute( "aria-label" , Text.get( "account.device_qr" ) );
		Qr.draw( canvas , link );
		const time = new Date( made.expires_at ).toLocaleTimeString( [] , { hour: "numeric" , minute: "2-digit" } );
		document.getElementById( "device-ends" ).textContent = Text.get( "account.device_ends" , { time } );
		document.getElementById( "device-result" ).hidden = false;
		button.textContent = Text.get( "account.device_again" );
	},

	// forAppLink is what Owner.forLink is, for a link that opens one app.
	async forAppLink( { id: app , accounts } ) {
		const [ id , key ] = [ Transport.newId() , Crypt.random( 32 ) ];
		const sealed = Crypt.seal( key , "app.link" , [ id , app ] , Crypt.utf8( JSON.stringify( await AppKeys.gather( accounts ) ) ) );
		return { key: Crypt.base64( key ) , input: { id , app_keys: Crypt.base64( sealed ) } };
	},

	// showApps offers links for the apps that have an address of their own.
	async showApps() {
		this.apps = ( await Transport.send( "apps.list" ) ).items.filter( ( { address } ) => address );
		const select = document.getElementById( "device-opens" );
		const options = this.apps.map( ( { id , name } ) => new Option( Text.get( "account.device_app" , { name } ) , id ) );
		select.replaceChildren( new Option( Text.get( "account.device_everything" ) , "" ) , ...options );
		document.getElementById( "device-choice" ).hidden = options.length === 0;
	},

	// nameAt gives the name of the app at an address.
	nameAt( address ) {
		return this.apps.find( ( app ) => app.address === address )?.name ?? address;
	},

	// showOpens says who can open the docs of this person. The owner has nobody to be told about.
	async showOpens() {
		const { list } = Owner.version;
		const name = list.person ? await Picks.told( list , Owner.found ?? await Owner.catchUp() ) : null;
		if ( name ) document.getElementById( "account-opens-text" ).textContent = Text.get( name );
		document.getElementById( "account-opens" ).hidden = !name;
	},

	// showOwner says whether this browser can open the owner's docs, and offers what is
	// left to do about it.
	showOwner() {
		document.getElementById( "account-closed" ).hidden = Owner.isOpen;
		if ( !Owner.isOpen ) SignIn.showWays( "ways-account" );
		document.getElementById( "account-recovery" ).hidden = !Owner.isOpen || Owner.hasRecovery();
		const passkey = document.getElementById( "account-passkey" );
		if ( passkey.hidden && Owner.isOpen && Passkey.isPossible() ) {
			Passkey.show( document.getElementById( "passkey-account" ) , () => Devices.show() );
			passkey.hidden = false;
		}
	},
};
