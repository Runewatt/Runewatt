// Imported first in main.ts: takes a share link's secret out of the address before the router
// (created when its module loads) ever reads it.
import { captureShareFromLocation } from './link'

captureShareFromLocation()
