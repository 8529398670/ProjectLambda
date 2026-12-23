import { test as base } from "@playwright/test";
import { OtherSite , TestHost } from "./host.js";

export { expect } from "@playwright/test";

export const test = base.extend( {
     host: [ async ( {} , use ) => {
          const host = await TestHost.start();
          await use( host );
          await host.stop();
     } , { scope: "worker" , timeout: 60_000 } ],

     other: async ( {} , use ) => {
          const site = await OtherSite.start();
          await use( site );
          await site.stop();
     },

     baseURL: async ( { host } , use ) => use( host.address ),

     // owner is a page whose browser is signed in.
     owner: async ( { page , host } , use ) => {
          const [ name , value ] = ( await host.useLink() ).split( "=" );
          await page.context().addCookies( [ { name , value , url: host.address , httpOnly: true , sameSite: "Lax" } ] );
          await use( page );
     },
} );

// frameOf waits for the page in the frame and gives its frame.
export async function frameOf( page ) {
     await page.frameLocator( "#frame-place iframe" ).locator( "html[data-started]" ).waitFor();
     return page.frames().find( ( frame ) => frame.parentFrame() === page.mainFrame() );
}

// callsOf collects every call to the host from now on.
export function callsOf( page ) {
     const calls = [];
     page.on( "request" , ( request ) => {
          if ( request.url().endsWith( "/_host/api" ) ) calls.push( request.postDataJSON() );
     } );
     return calls;
}
