// The home screen: every app that the person can open.
const Home = {
	// What the host said last, and the one account that is shown, if not all are.
	apps: [],
	accounts: [],
	only: "",
	// Counts the searches, so that a slow one does not cover a later one.
	turn: 0,

	start() {
		const words = document.getElementById( "home-words" );
		words.placeholder = Text.get( "home.search" );
		words.setAttribute( "aria-label" , Text.get( "home.search" ) );
		words.addEventListener( "input" , () => { if ( !words.value.trim() ) this.search( "" ); } );
		document.getElementById( "home-search" ).addEventListener( "submit" , ( event ) => {
			event.preventDefault();
			Screen.clear();
			this.search( words.value.trim() ).catch( ( error ) => Screen.explain( error ) );
		});
		const choice = document.getElementById( "home-account" );
		choice.setAttribute( "aria-label" , Text.get( "switch.heading" ) );
		choice.addEventListener( "change" , () => {
			this.only = choice.value;
			this.draw();
			Screen.clear();
			this.search( words.value.trim() ).catch( ( error ) => Screen.explain( error ) );
		});
	},

	show( { items , accounts } , isOwner ) {
		Object.assign( this , { apps: items , accounts } );
		Find.forget();
		this.turn++;
		if ( !accounts.some( ( { id } ) => id === this.only ) ) this.only = "";
		const choice = document.getElementById( "home-account" );
		choice.replaceChildren( new Option( Text.get( "switch.all" ) , "" ) , ...accounts.map( ( account ) => new Option( Switch.nameOf( account ) , account.id ) ) );
		choice.value = this.only;
		choice.hidden = accounts.length < 2;
		document.getElementById( "home-words" ).value = "";
		document.getElementById( "home-search" ).hidden = !isOwner;
		document.getElementById( "home-tools" ).hidden = items.length === 0 || !isOwner && choice.hidden;
		document.getElementById( "home-found" ).hidden = true;
		this.draw();
		Screen.show( "home" );
	},

	draw() {
		const apps = this.apps.filter( ( { opens_as } ) => !this.only || opens_as.includes( this.only ) );
		document.getElementById( "home-apps" ).replaceChildren( ...apps.map( ( app ) => this.tile( app ) ) );
		document.getElementById( "home-empty" ).hidden = apps.length > 0;
	},

	async search( words ) {
		const turn = ++this.turn;
		const box = document.getElementById( "home-found" );
		const list = document.getElementById( "home-apps" );
		const show = ( isFound ) => { box.hidden = !isFound; list.hidden = isFound; };
		if ( !words ) return show( false );
		box.replaceChildren( Build.card( "" , Build.line( Text.get( "home.searching" ) ) ) );
		show( true );
		const isLate = () => turn !== this.turn;
		const accounts = this.accounts.filter( ( { id } ) => !this.only || id === this.only );
		try {
			const found = await Find.search( words , accounts , this.apps , isLate );
			if ( isLate() ) return;
			box.replaceChildren( Build.card( "" , Build.rows( found.map( ( one ) => Find.row( one , accounts.length < 2 ) ) , Text.get( "home.not_found" ) ) ) );
			Screen.announce( Text.get( "home.found" , { count: found.length } ) );
		} catch ( error ) {
			if ( isLate() ) return;
			show( false );
			throw error;
		}
	},

	// tile is one app. If several accounts can open it, there is a small choice below.
	tile( app ) {
		const accounts = this.accounts.filter( ( { id } ) => app.opens_as.includes( id ) && ( !this.only || id === this.only ) );
		const link = this.link( app );
		if ( this.only ) link.addEventListener( "click" , () => { Switch.id = this.only; } );
		const links = app.links?.length > 0 && this.links( app.links );
		if ( accounts.length < 2 ) return links ? Build.make( "div" , "shell-app-box" , link , links ) : link;
		const choice = Build.make( "div" , "shell-app-accounts" , ...accounts.map( ( account ) => {
			const button = Build.button( Switch.nameOf( account ) , () => Switch.open( account.id , `/${app.slug}` ) , "btn-outline-secondary btn-sm" );
			button.setAttribute( "aria-label" , Text.get( "switch.open_as" , { app: app.name , account: Switch.nameOf( account ) } ) );
			return button;
		}));
		return Build.make( "div" , "shell-app-box" , link , choice , links );
	},

	// links are the others that the file of the app names, such as its repo. They open beside this.
	links( all ) {
		return Build.make( "div" , "shell-app-accounts" , ...all.map( ( { name , address } ) => {
			const link = Build.make( "a" , "btn btn-link btn-sm" , name );
			link.href = address;
			if ( !address.startsWith( "/" ) ) Object.assign( link , { target: "_blank" , rel: "noopener noreferrer" } );
			return link;
		}));
	},

	link( app ) {
		const link = document.createElement( "a" );
		link.className = "shell-app";
		// With several accounts, the host leads to its own address, and tells it which one is open.
		link.href = app.address && app.opens_as.length < 2 ? app.address : "/" + app.slug;

		const mark = document.createElement( "span" );
		mark.className = "shell-mark";
		if ( app.color ) {
			mark.style.backgroundColor = app.color;
			mark.style.color = this.isLight( app.color ) ? "#000000" : "#ffffff";
		}
		const icon = document.createElement( "i" );
		icon.classList.add( "bi" , "bi-" + ( app.icon ?? "app" ) );
		icon.setAttribute( "aria-hidden" , "true" );
		mark.append( icon );

		const words = document.createElement( "span" );
		words.className = "shell-app-words";
		const name = document.createElement( "strong" );
		name.textContent = app.name;
		words.append( name );
		if ( app.description ) {
			const description = document.createElement( "span" );
			description.className = "text-body-secondary small";
			description.textContent = app.description;
			words.append( description );
		}
		link.append( mark , words );
		return link;
	},

	// isLight says whether black can be read better on a color than white, by the
	// contrast rule of WCAG.
	isLight( color ) {
		const part = ( start ) => {
			const value = parseInt( color.slice( start , start + 2 ) , 16 ) / 255;
			return value <= 0.04045 ? value / 12.92 : ( ( value + 0.055 ) / 1.055 ) ** 2.4;
		};
		return 0.2126 * part( 1 ) + 0.7152 * part( 3 ) + 0.0722 * part( 5 ) > 0.179;
	},
};
