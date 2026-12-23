// My account.
const Account = {
	start() {
		const link = document.getElementById( "device-link" );
		document.getElementById( "device-button" ).addEventListener( "click" , ( event ) => Screen.busy( event.target , () => this.makeLink( event.target ) ) );
		document.getElementById( "device-copy" ).addEventListener( "click" , ( event ) => Screen.copy( event.target , link.value , link ) );
		Devices.start();
		link.addEventListener( "focus" , () => link.select() );
		document.getElementById( "sign-out-button" ).addEventListener( "click" , ( event ) => Screen.busy( event.target , async () => {
			await Owner.signOut();
			location.replace( "/" );
		} ) );
	},

	async makeLink( button ) {
		await Owner.open();
		// Another device may have made a new secret since this was opened.
		if ( Owner.isOpen ) await Owner.catchUp();
		// Only a browser that can open docs can pass that on. The link's own key is added
		// here, and the host never sees it.
		const docs = Owner.isOpen ? Owner.forLink() : null;
		const made = await Transport.send( "session.new_link" , docs?.input );
		if ( docs ) made.link += "&key=" + docs.key;
		document.getElementById( "device-link" ).value = made.link;
		const canvas = document.getElementById( "device-qr" );
		canvas.setAttribute( "aria-label" , Text.get( "account.device_qr" ) );
		Qr.draw( canvas , made.link );
		const time = new Date( made.expires_at ).toLocaleTimeString( [] , { hour: "numeric" , minute: "2-digit" } );
		document.getElementById( "device-ends" ).textContent = Text.get( "account.device_ends" , { time } );
		document.getElementById( "device-result" ).hidden = false;
		button.textContent = Text.get( "account.device_again" );
	},

	// showOwner says whether this browser can open the owner's docs, and offers what is
	// left to do about it.
	showOwner() {
		document.getElementById( "account-closed" ).hidden = Owner.isOpen;
		if ( !Owner.isOpen ) SignIn.showWays( "ways-account" );
		const passkey = document.getElementById( "account-passkey" );
		if ( passkey.hidden && Owner.isOpen && Passkey.isPossible() ) {
			Passkey.show( document.getElementById( "passkey-account" ) , () => Devices.show() );
			passkey.hidden = false;
		}
	},
};
