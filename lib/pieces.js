// The ready-made pieces: elements whose names start with host-. They work with the keyboard, by
// touch and with a screen reader, and have the colors of the theme. They keep what is in them
// where the page can reach it, so its own styles and scripts work there too.
( () => {
	// Everything in an element that can have the focus and is on the screen.
	const reachable = ( within ) => [ ...within.querySelectorAll( "a[href], button, input, select, textarea, summary, [tabindex]" ) ]
		.filter( ( element ) => !element.disabled && element.tabIndex >= 0 && element.checkVisibility() );

	let lastId = 0;
	const idOf = ( element ) => ( element.id ||= `piece-${++lastId}` );

	// A dialog over everything else. What is in it is on the screen only while it is open. show
	// opens it and gives what it was closed with: the data-close of the button that was pressed,
	// or nothing for Escape. Its first heading is its name.
	class HostDialog extends HTMLElement {
		#dialog = null;
		#finish = null;
		#before = null;

		get isOpen() {
			return this.#dialog?.open ?? false;
		}

		// The browser's own dialog is made only now, when everything in it has arrived.
		#build() {
			if ( this.#dialog ) return;
			this.#dialog = document.createElement( "dialog" );
			this.#dialog.append( ...this.childNodes );
			this.append( this.#dialog );
			this.#dialog.addEventListener( "cancel" , ( event ) => {
				// A field for a file sends one too.
				if ( event.target !== this.#dialog ) return;
				event.preventDefault();
				this.close();
			} );
			this.#dialog.addEventListener( "click" , ( event ) => {
				const button = event.target.closest( "[data-close]" );
				if ( button ) this.close( button.dataset.close );
			} );
		}

		show() {
			this.#build();
			if ( this.isOpen ) this.close();
			const heading = this.#dialog.querySelector( "h1, h2, h3, h4" );
			if ( heading ) this.#dialog.setAttribute( "aria-labelledby" , idOf( heading ) );
			this.#before = document.activeElement;
			this.setAttribute( "open" , "" );
			this.#dialog.showModal();
			const start = this.#dialog.querySelector( "[autofocus]" ) ?? heading ?? reachable( this.#dialog )[ 0 ];
			if ( start === heading && heading ) {
				heading.tabIndex = -1;
				heading.dataset.pieceStart = "";
			}
			start?.focus();
			return new Promise( ( resolve ) => { this.#finish = resolve; } );
		}

		close( answer ) {
			if ( !this.isOpen ) return;
			this.#dialog.close();
			this.removeAttribute( "open" );
			if ( this.#before?.isConnected ) this.#before.focus();
			this.#finish?.( answer );
			this.#finish = null;
			this.dispatchEvent( new CustomEvent( "close" , { detail: answer } ) );
		}
	}

	// A button and the list that it opens. The first element in it is the button, and the second
	// one has the buttons and links of the list.
	class HostMenu extends HTMLElement {
		#isReady = false;
		#typed = "";
		#typedAt = 0;

		connectedCallback() {
			if ( document.readyState === "loading" ) addEventListener( "DOMContentLoaded" , () => this.#start() , { once: true } );
			else this.#start();
		}

		get #button() {
			return this.children[ 0 ];
		}

		get #list() {
			return this.children[ 1 ];
		}

		get #items() {
			return [ ...this.#list.querySelectorAll( "a[href], button" ) ].filter( ( item ) => !item.disabled && item.checkVisibility() );
		}

		get isOpen() {
			return this.#isReady && !this.#list.hidden;
		}

		#start() {
			if ( this.#isReady || this.children.length < 2 ) return;
			this.#isReady = true;
			this.#list.setAttribute( "role" , "menu" );
			this.#list.setAttribute( "aria-labelledby" , idOf( this.#button ) );
			this.#list.hidden = true;
			this.#button.setAttribute( "aria-haspopup" , "menu" );
			this.#button.setAttribute( "aria-expanded" , "false" );
			this.#button.setAttribute( "aria-controls" , idOf( this.#list ) );
			this.#button.addEventListener( "click" , () => { if ( this.isOpen ) this.close(); else this.open(); } );
			this.addEventListener( "keydown" , ( event ) => this.#press( event ) );
			this.#list.addEventListener( "click" , ( event ) => { if ( event.target.closest( "a, button" ) ) this.close(); } );
			this.addEventListener( "focusout" , ( { relatedTarget } ) => { if ( this.isOpen && relatedTarget && !this.contains( relatedTarget ) ) this.close( false ); } );
			const leave = ( event ) => { if ( this.isOpen && !this.contains( event.target ) ) this.close( false ); };
			document.addEventListener( "pointerdown" , leave , true );
			// A press in the frame of a page is seen only as this.
			addEventListener( "blur" , () => { if ( this.isOpen ) this.close( false ); } );
			addEventListener( "resize" , () => { if ( this.isOpen ) this.close( false ); } );
		}

		open( at = 0 ) {
			for ( const item of this.#list.querySelectorAll( "a, button" ) ) {
				item.setAttribute( "role" , "menuitem" );
				item.tabIndex = -1;
			}
			this.#typed = "";
			this.#list.hidden = false;
			this.#button.setAttribute( "aria-expanded" , "true" );
			this.#place();
			this.#items.at( at )?.focus();
		}

		close( isBack = true ) {
			this.#list.hidden = true;
			this.#button.setAttribute( "aria-expanded" , "false" );
			if ( isBack ) this.#button.focus();
		}

		// place puts the list under the button, or over it where there is more room, and always
		// inside the window.
		#place() {
			const { style } = this.#list;
			Object.assign( style , { top: "0" , left: "0" , maxHeight: "" } );
			const [ button , list ] = [ this.#button.getBoundingClientRect() , this.#list.getBoundingClientRect() ];
			const [ wide , high , gap ] = [ document.documentElement.clientWidth , window.innerHeight , 4 ];
			const [ above , below ] = [ button.top - 2 * gap , high - button.bottom - 2 * gap ];
			const isBelow = list.height <= below || below >= above;
			const height = Math.min( list.height , isBelow ? below : above );
			style.maxHeight = `${height}px`;
			style.top = `${isBelow ? button.bottom + gap : button.top - gap - height}px`;
			const isAtEnd = button.left + list.width > wide - 2 * gap;
			style.left = `${Math.max( 2 * gap , isAtEnd ? Math.min( button.right , wide - 2 * gap ) - list.width : button.left )}px`;
		}

		#press( event ) {
			const { key } = event;
			if ( !this.isOpen ) {
				if ( event.target !== this.#button || ![ "ArrowDown" , "ArrowUp" ].includes( key ) ) return;
				event.preventDefault();
				return this.open( key === "ArrowDown" ? 0 : -1 );
			}
			const items = this.#items;
			const at = items.indexOf( document.activeElement );
			const to = { ArrowDown: ( at + 1 ) % items.length , ArrowUp: ( at - 1 + items.length ) % items.length , Home: 0 , End: items.length - 1 }[ key ];
			if ( key === "Tab" ) return this.close();
			if ( key === "Escape" ) this.close();
			else if ( to !== undefined ) items[ to ]?.focus();
			else if ( key.length === 1 && key !== " " && !event.ctrlKey && !event.metaKey && !event.altKey ) this.#find( key , items , at );
			else return;
			event.preventDefault();
			event.stopPropagation();
		}

		// find goes to the next item that starts with what was typed in the last moment.
		#find( key , items , at ) {
			this.#typed = Date.now() - this.#typedAt > 700 ? key : this.#typed + key;
			this.#typedAt = Date.now();
			// The same letter again goes on to the next one.
			if ( [ ...this.#typed ].every( ( letter ) => letter === key ) ) this.#typed = key;
			const from = this.#typed.length > 1 ? at : at + 1;
			const order = [ ...items.slice( from ) , ...items.slice( 0 , from ) ];
			order.find( ( item ) => item.textContent.trim().toLowerCase().startsWith( this.#typed.toLowerCase() ) )?.focus();
		}
	}

	for ( const [ name , piece ] of Object.entries( { "host-dialog": HostDialog , "host-menu": HostMenu } ) ) customElements.define( name , piece );
} )();
