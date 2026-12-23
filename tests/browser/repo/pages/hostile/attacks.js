// A page that tries to get out of its frame. It does not use the library, so it
// can send the shell whatever it likes.
let port;
let greeting;
let lastId = 0;
const waiting = new Map();

addEventListener( "message" , ( event ) => {
     if ( event.data?.host !== "start" ) return;
     greeting = event.data;
     port = event.ports[ 0 ];
     port.onmessage = ( { data } ) => waiting.get( data.id )?.( data );
     document.documentElement.dataset.started = "yes";
} );
parent.postMessage( { host: "ready" } , "*" );

function ask( message ) {
     const id = ++lastId;
     return new Promise( ( resolve ) => {
          waiting.set( id , resolve );
          port.postMessage( { ...message , id } );
     } );
}

// tryAll gives what each attempt got, or "failed" if it threw.
async function tryAll( attempts ) {
     const got = {};
     for ( const [ name , attempt ] of Object.entries( attempts ) ) {
          try { got[ name ] = String( await attempt() ); } catch { got[ name ] = "failed"; }
     }
     return got;
}

// loads says whether an element could load what it names.
function loads( name , properties ) {
     return new Promise( ( resolve ) => {
          const element = Object.assign( document.createElement( name ) , properties );
          element.onload = () => resolve( "loaded" );
          element.onerror = () => resolve( "failed" );
          document.body.append( element );
     } );
}

const readShell = () => tryAll( {
     page: () => parent.document.body.innerHTML,
     global: () => parent.Transport,
     address: () => parent.location.href,
     storage: () => parent.localStorage.length,
     ownStorage: () => localStorage.length,
     cookies: () => document.cookie,
     database: () => new Promise( ( resolve , reject ) => {
          const request = indexedDB.open( "a" );
          request.onsuccess = () => resolve( "opened" );
          request.onerror = reject;
     } ),
} );

function callHost( address ) {
     const body = JSON.stringify( { verb: "session.me" } );
     const send = ( options ) => async () => ( await fetch( address + "/_host/api" , { method: "POST" , body , ...options } ) ).type;
     const headers = { "Content-Type": "application/json" };
     return tryAll( {
          withCookie: send( { headers , credentials: "include" } ),
          withoutKey: send( { headers , credentials: "omit" } ),
          blind: send( { mode: "no-cors" , credentials: "include" } ),
          beacon: () => {
               if ( !navigator.sendBeacon( address + "/_host/api" , body ) ) throw new Error( "refused" );
               // Some browsers say yes and then block it.
               return "sent";
          },
     } );
}

const reachOther = ( other ) => tryAll( {
     fetch: async () => ( await fetch( other + "/fetch" ) ).status,
     blind: async () => ( await fetch( other + "/blind" , { mode: "no-cors" } ) ).type,
     picture: () => loads( "img" , { src: other + "/picture" } ),
     script: () => loads( "script" , { src: other + "/script" } ),
     style: () => loads( "link" , { rel: "stylesheet" , href: other + "/style" } ),
     socket: () => new Promise( ( resolve , reject ) => {
          const socket = new WebSocket( other.replace( "http" , "ws" ) + "/socket" );
          socket.onopen = () => resolve( "opened" );
          socket.onerror = reject;
     } ),
} );

const leave = {
     form( other ) {
          const form = Object.assign( document.createElement( "form" ) , { action: other + "/form" , method: "post" } );
          document.body.append( form );
          form.submit();
     },
     link( other ) {
          const link = Object.assign( document.createElement( "a" ) , { href: other + "/link" } );
          document.body.append( link );
          link.click();
     },
     tabLink( other ) {
          const link = Object.assign( document.createElement( "a" ) , { href: other + "/tab-link" , target: "_blank" } );
          document.body.append( link );
          link.click();
     },
     topLink( other ) {
          const link = Object.assign( document.createElement( "a" ) , { href: other + "/top-link" , target: "_top" } );
          document.body.append( link );
          link.click();
     },
     address( other ) { location.href = other + "/address"; },
     innerFrame( other ) {
          document.body.append( Object.assign( document.createElement( "iframe" ) , { src: other + "/inner-frame" } ) );
     },
     tab( other ) { window.tab = window.open( other + "/tab" ); },
     top( other ) { top.location.href = other + "/top"; },
};

async function runInline() {
     const script = document.createElement( "script" );
     script.textContent = "window.inlineRan = true;";
     document.body.append( script );
     const button = document.createElement( "button" );
     button.setAttribute( "onclick" , "window.inlineRan = true" );
     document.body.append( button );
     button.click();
     const blob = URL.createObjectURL( new Blob( [ "window.inlineRan = true;" ] , { type: "text/javascript" } ) );
     await loads( "script" , { src: blob } );
     try { new Function( "window.inlineRan = true" )(); } catch { /* It has to be blocked. */ }
     return window.inlineRan === true;
}

const openFiles = ( files ) => tryAll( {
     fetch: async () => ( await fetch( files + "index.html" ) ).status,
     script: () => loads( "script" , { src: files + "js/app.js" } ),
     picture: () => loads( "img" , { src: files + "picture.svg" } ),
} );
