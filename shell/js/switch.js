// Which account is open, for whoever has several. Each tab has its own. The host knows the last
// one of the browser, for tabs that have none yet.
const Switch = {
	KEY: "account",

	// Those that can open the page that is shown, and what the host was last told.
	accounts: [],
	told: "",
	isStarted: false,

	// get gives the account of this tab, or nothing.
	get id() {
		return sessionStorage.getItem( this.KEY ) ?? undefined;
	},

	set id( id ) {
		sessionStorage.setItem( this.KEY , id );
	},

	// begin is for the first page of a tab. Whoever comes to an app at its own address was at the
	// host's before, and what was open there counts. After a reload the tab keeps its own.
	begin() {
		if ( this.isStarted ) return;
		this.isStarted = true;
		const [ how ] = performance.getEntriesByType( "navigation" );
		if ( Shell.main && how?.type === "navigate" ) sessionStorage.removeItem( this.KEY );
	},

	forget() {
		sessionStorage.removeItem( this.KEY );
		this.told = "";
	},

	nameOf( { name , instance } ) {
		return `${name} · ${instance.name}`;
	},

	// take is for a page that opens. If the account of the tab cannot open it, the host chose
	// another one, and then it says so.
	take( { me , accounts , app } ) {
		const before = this.id;
		this.accounts = accounts;
		this.id = me.id;
		this.draw( me.id );
		const own = accounts.find( ( { id } ) => id === me.id );
		if ( before && before !== me.id ) Undo.say( Text.get( "switch.switched" , { account: this.nameOf( own ) } ) );
		if ( accounts.length > 1 ) this.tell( me.id , app.id );
	},

	// leave is for the screens of the shell, which are about no account or about all of them.
	leave() {
		this.accounts = [];
		this.draw( "" );
	},

	// tell lets the host know what the next tab opens. Nothing waits for it.
	tell( account , app ) {
		const now = `${account} ${app}`;
		if ( now === this.told ) return;
		this.told = now;
		Transport.send( "accounts.last" , { account , app } ).catch( ( error ) => {
			this.told = "";
			console.error( error );
		} );
	},

	draw( open ) {
		const list = document.getElementById( "bar-accounts" );
		list.setAttribute( "aria-label" , Text.get( "switch.heading" ) );
		list.hidden = this.accounts.length < 2;
		list.replaceChildren( ...list.hidden ? [] : this.accounts.map( ( account ) => this.item( account , account.id === open ) ) );
	},

	item( account , isOpen ) {
		const name = Build.make( "span" , "" , this.nameOf( account ) );
		const item = Build.make( "button" , "" , Build.icon( isOpen ? "person-check" : "person" ) , name );
		item.type = "button";
		if ( isOpen ) {
			item.setAttribute( "aria-current" , "true" );
			name.append( Build.make( "span" , "visually-hidden" , ` (${Text.get( "switch.open" )})` ) );
		}
		item.addEventListener( "click" , () => { if ( !isOpen ) this.to( account.id ).catch( ( error ) => Screen.explain( error ) ); } );
		return item;
	},

	// to opens the page that is shown with another account, from its start: what is on it can be
	// a doc that the other one does not have.
	async to( account ) {
		const page = Page.current;
		if ( !page || !await Manage.canLeave() ) return;
		await this.open( account , ( Shell.main ? "" : `/${page.app.slug}` ) + page.page );
	},

	// open opens an address with an account.
	async open( account , path ) {
		this.id = account;
		await Shell.visit( path.replace( /\/$/ , "" ) || "/" );
	},
};
