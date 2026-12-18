//! WATI HTTP operations from https://docs.wati.io/reference/introduction (edition 2.8).
//! Stable operation IDs are persisted in policies. Path parameters never enter logs.
use serde::Serialize;
use url::Url;

#[derive(Serialize)]
pub struct Operation {
    pub id: &'static str,
    pub group: &'static str,
    pub name: &'static str,
    pub method: &'static str,
    pub path: &'static str,
    pub query: &'static str,
    pub docs: &'static str,
}

macro_rules! operation {
    ($id:literal,$group:literal,$name:literal,$method:literal,$path:literal,$query:literal,$docs:literal) => {
        Operation {
            id: $id,
            group: $group,
            name: $name,
            method: $method,
            path: $path,
            query: $query,
            docs: $docs,
        }
    };
}

#[rustfmt::skip]
pub static OPERATIONS: &[Operation] = &[
    operation!("messagetemplate_sendtemplatemessages", "Templates", "Send template message", "POST", "/api/ext/v3/messageTemplates/send", "", "reference/messagetemplate_sendtemplatemessages"),
    operation!("conversations_sendtext", "Conversations", "Send text message", "POST", "/api/ext/v3/conversations/messages/text", "", "reference/conversations_sendtext"),
    operation!("messagetemplate_getmessagetemplates", "Templates", "List templates", "GET", "/api/ext/v3/messageTemplates", "page_number=1&page_size=20", "reference/messagetemplate_getmessagetemplates"),
    operation!("sendtemplatemessage", "Legacy", "Send template message (v1)", "POST", "/api/v1/sendTemplateMessage", "whatsappNumber={whatsappNumber}", "v2.5/reference/sendtemplatemessage"),
    operation!("sendsessionmessage", "Legacy", "Send session message", "POST", "/api/v1/sendSessionMessage/{target}", "messageText={messageText}", "reference/sendsessionmessage"),
    operation!("createwhatsapptemplatev1", "Legacy", "Create template", "POST", "/api/v1/whatsApp/templates", "", "reference/createwhatsapptemplatev1"),
    operation!("channels_getchannels", "Channels", "List channels", "GET", "/api/ext/v3/channels", "page_number=1&page_size=20", "reference/channels_getchannels"),
    operation!("conversations_getmessagesbyconversationid", "Conversations", "Read conversation messages", "GET", "/api/ext/v3/conversations/{target}/messages", "page_number=1&page_size=20", "reference/conversations_getmessagesbyconversationid"),
    operation!("conversations_sendtypingindicator", "Conversations", "Show typing indicator", "POST", "/api/ext/v3/conversations/typingIndicator", "", "reference/conversations_sendtypingindicator"),
    operation!("conversations_sendfile", "Conversations", "Send file", "POST", "/api/ext/v3/conversations/messages/file", "", "reference/conversations_sendfile"),
    operation!("conversations_sendfileviaurl", "Conversations", "Send file by URL", "POST", "/api/ext/v3/conversations/messages/fileViaUrl", "", "reference/conversations_sendfileviaurl"),
    operation!("conversations_getmediafilebymessageid", "Conversations", "Download message media", "GET", "/api/ext/v3/conversations/messages/file/{message_id}", "", "reference/conversations_getmediafilebymessageid"),
    operation!("conversations_assignconversationoperator", "Conversations", "Assign operator", "PUT", "/api/ext/v3/conversations/{target}/operator", "", "reference/conversations_assignconversationoperator"),
    operation!("conversations_updateconversationstatus", "Conversations", "Update conversation status", "PUT", "/api/ext/v3/conversations/{target}/status", "", "reference/conversations_updateconversationstatus"),
    operation!("conversations_sendinteractivemessage", "Conversations", "Send interactive message", "POST", "/api/ext/v3/conversations/messages/interactive", "", "reference/conversations_sendinteractivemessage"),
    operation!("addconversationtag", "Conversations", "Add tag", "POST", "/api/ext/v3/conversations/{target_conv}/tags", "", "reference/addconversationtag"),
    operation!("removeconversationtag", "Conversations", "Remove tag", "DELETE", "/api/ext/v3/conversations/{target_conv}/tags/{tagName}", "", "reference/removeconversationtag"),
    operation!("conversations_listconversations", "Conversations", "List conversations", "GET", "/api/ext/v3/conversations", "page_number=1&page_size=20", "reference/conversations_listconversations"),
    operation!("conversationquery_queryconversations", "Conversations", "Search conversations", "POST", "/api/ext/v3/conversations/query", "", "reference/conversationquery_queryconversations"),
    operation!("conversationquery_getconversationscan", "Conversations", "Check scan", "GET", "/api/ext/v3/conversations/scans/{scanId}", "", "reference/conversationquery_getconversationscan"),
    operation!("conversationquery_getconversationscanresults", "Conversations", "Read scan results", "GET", "/api/ext/v3/conversations/scans/{scanId}/results", "", "reference/conversationquery_getconversationscanresults"),
    operation!("conversationquery_cancelconversationscan", "Conversations", "Cancel scan", "POST", "/api/ext/v3/conversations/scans/{scanId}/cancel", "", "reference/conversationquery_cancelconversationscan"),
    operation!("contacts_addcontact", "Contacts", "Add contact", "POST", "/api/ext/v3/contacts", "", "reference/contacts_addcontact"),
    operation!("contacts_getcontactlist", "Contacts", "List contacts", "GET", "/api/ext/v3/contacts", "page_number=1&page_size=20", "reference/contacts_getcontactlist"),
    operation!("contacts_updatecontactlist", "Contacts", "Update contacts", "PUT", "/api/ext/v3/contacts", "", "reference/contacts_updatecontactlist"),
    operation!("contacts_getcontactdetail", "Contacts", "Get contact", "GET", "/api/ext/v3/contacts/{target}", "", "reference/contacts_getcontactdetail"),
    operation!("contacts_assignteamtocontact", "Contacts", "Assign contact to teams", "PUT", "/api/ext/v3/contacts/teams", "", "reference/contacts_assignteamtocontact"),
    operation!("contacts_getcontactcount", "Contacts", "Count contacts", "GET", "/api/ext/v3/contacts/count", "", "reference/contacts_getcontactcount"),
    operation!("deletecontact", "Contacts", "Delete contact", "DELETE", "/api/ext/v3/contacts/{target}", "", "reference/deletecontact"),
    operation!("messagetemplate_getmessagetemplate", "Templates", "Get template", "GET", "/api/ext/v3/messageTemplates/{template_id}", "", "reference/messagetemplate_getmessagetemplate"),
    operation!("messagetemplate_scheduletemplatemessages", "Templates", "Schedule template messages", "POST", "/api/ext/v3/messageTemplates/schedule", "", "reference/messagetemplate_scheduletemplatemessages"),
    operation!("campaigns_getbroadcasts", "Broadcasts", "List campaigns", "GET", "/api/ext/v3/broadcasts", "page_number=1&page_size=20", "reference/campaigns_getbroadcasts"),
    operation!("campaigns_getbroadcast", "Broadcasts", "Get campaign", "GET", "/api/ext/v3/broadcasts/{broadcast_id}", "", "reference/campaigns_getbroadcast"),
    operation!("campaigns_getbroadcastrecipients", "Broadcasts", "List campaign recipients", "GET", "/api/ext/v3/broadcasts/{broadcast_id}/recipients", "page_number=1&page_size=20", "reference/campaigns_getbroadcastrecipients"),
    operation!("campaigns_getbroadcastsoverview", "Broadcasts", "Campaign overview", "GET", "/api/ext/v3/broadcasts/overview", "date_from={date_from}&date_to={date_to}", "reference/campaigns_getbroadcastsoverview"),
    operation!("estimatebroadcastcost", "Broadcasts", "Estimate broadcast cost", "POST", "/api/ext/v3/broadcasts/estimate-cost", "", "reference/estimatebroadcastcost"),
    operation!("calls_getcalllogs", "Calls", "List calls", "GET", "/api/ext/v3/calls", "", "reference/calls_getcalllogs"),
    operation!("calls_getcallrecording", "Calls", "Get recording", "GET", "/api/ext/v3/calls/{call_id}/recording", "", "reference/calls_getcallrecording"),
    operation!("calls_getcalltranscript", "Calls", "Get transcript", "GET", "/api/ext/v3/calls/{call_id}/transcript", "", "reference/calls_getcalltranscript"),
    operation!("calls_getcallsummary", "Calls", "Get call summary", "GET", "/api/ext/v3/calls/{call_id}/summary", "", "reference/calls_getcallsummary"),
    operation!("calls_getbatchrecordings", "Calls", "Get recordings in bulk", "POST", "/api/ext/v3/calls/batch/recordings", "", "reference/calls_getbatchrecordings"),
    operation!("calls_getbatchtranscripts", "Calls", "Get transcripts in bulk", "POST", "/api/ext/v3/calls/batch/transcripts", "", "reference/calls_getbatchtranscripts"),
    operation!("calls_getbatchsummaries", "Calls", "Get summaries in bulk", "POST", "/api/ext/v3/calls/batch/summaries", "", "reference/calls_getbatchsummaries"),
    operation!("getcallpermissions", "Calls", "Check calling permission", "GET", "/api/ext/v3/calls/permissions", "business_phone_number={business_phone_number}", "reference/getcallpermissions"),
    operation!("requestcallpermission", "Calls", "Request calling permission", "POST", "/api/ext/v3/calls/permissions/requests", "", "reference/requestcallpermission"),
    operation!("acceptcall", "Calls", "Answer call", "POST", "/api/ext/v3/calls/{call_id}/accept", "", "reference/acceptcall"),
    operation!("rejectcall", "Calls", "Reject call", "POST", "/api/ext/v3/calls/{call_id}/reject", "", "reference/rejectcall"),
    operation!("hangupcall", "Calls", "End call", "POST", "/api/ext/v3/calls/{call_id}/hangup", "", "reference/hangupcall"),
    operation!("getcallstate", "Calls", "Check call state", "GET", "/api/ext/v3/calls/{call_id}/state", "", "reference/getcallstate"),
    operation!("listcalltransfertargets", "Calls", "List transfer targets", "GET", "/api/ext/v3/calls/{call_id}/transfer-targets", "", "reference/listcalltransfertargets"),
    operation!("createcalltransfer", "Calls", "Transfer call", "POST", "/api/ext/v3/calls/{call_id}/transfers", "", "reference/createcalltransfer"),
    operation!("getcalltransfer", "Calls", "Get transfer", "GET", "/api/ext/v3/calls/{call_id}/transfers/{transfer_id}", "", "reference/getcalltransfer"),
    operation!("getinboundcallrouting", "Calls", "Get inbound routing", "GET", "/api/ext/v3/calls/inbound-routing", "business_phone_number={business_phone_number}", "reference/getinboundcallrouting"),
    operation!("setcallagentroutingenabled", "Calls", "Set agent routing", "PATCH", "/api/ext/v3/calls/inbound-routing/agent", "business_phone_number={business_phone_number}", "reference/setcallagentroutingenabled"),
    operation!("setcallcontactownerroutingenabled", "Calls", "Set contact owner routing", "PATCH", "/api/ext/v3/calls/inbound-routing/contact-owner", "", "reference/setcallcontactownerroutingenabled"),
    operation!("setinboundcallruleenabled", "Calls", "Set routing rule", "PATCH", "/api/ext/v3/calls/inbound-routing/rules/{rule_id}", "", "reference/setinboundcallruleenabled"),
    operation!("chatbots_getchatbotlist", "Chatbots", "List chatbots", "GET", "/api/ext/v3/chatbots", "page_number=1&page_size=20", "reference/chatbots_getchatbotlist"),
    operation!("chatbots_startchatbot", "Chatbots", "Start chatbot", "POST", "/api/ext/v3/chatbots/start", "", "reference/chatbots_startchatbot"),
    operation!("salesanalytics_getsalespipeline", "Sales Analytics", "Get sales pipeline", "POST", "/api/ext/v3/salesAnalytics/pipeline", "", "reference/salesanalytics_getsalespipeline"),
    operation!("salesanalytics_getleadstages", "Sales Analytics", "List lead stages", "GET", "/api/ext/v3/salesAnalytics/leadStages", "", "reference/salesanalytics_getleadstages"),
    operation!("getaccountcredits", "Account", "Get account credits", "GET", "/api/ext/v3/account/credits", "", "reference/getaccountcredits"),
    operation!("listsegments", "Segments", "List segments", "GET", "/api/ext/v3/segments", "", "reference/listsegments"),
    operation!("getsegment", "Segments", "Get segment", "GET", "/api/ext/v3/segments/{segmentId}", "", "reference/getsegment"),
    operation!("evaluatesegment", "Segments", "Evaluate filters", "POST", "/api/ext/v3/segments/evaluate", "", "reference/evaluatesegment"),
    operation!("listwebhooks", "Webhooks", "List webhooks", "GET", "/api/ext/v3/webhooks", "", "reference/listwebhooks"),
    operation!("getwebhook", "Webhooks", "Get webhook", "GET", "/api/ext/v3/webhooks/{id}", "", "reference/getwebhook"),
    operation!("updatewebhook", "Webhooks", "Update webhook", "PUT", "/api/ext/v3/webhooks/{id}", "", "reference/updatewebhook"),
    operation!("deletewebhook", "Webhooks", "Delete webhook", "DELETE", "/api/ext/v3/webhooks/{id}", "", "reference/deletewebhook"),
    operation!("listwebhookeventtypes", "Webhooks", "List event types", "GET", "/api/ext/v3/webhooks/event-types", "", "reference/listwebhookeventtypes"),
    operation!("createwebhooks", "Webhooks", "Create webhooks", "POST", "/api/ext/v3/webhooks", "", "reference/createwebhooks"),
    operation!("testwebhook", "Webhooks", "Test webhook", "POST", "/api/ext/v3/webhooks/test", "", "reference/testwebhook"),
    operation!("getwebhooklogs", "Webhooks", "List deliveries", "GET", "/api/ext/v3/webhooks/logs", "from={from}&to={to}", "reference/getwebhooklogs"),
    operation!("getwebhookmaxquota", "Webhooks", "Get webhook quota", "GET", "/api/ext/v3/webhooks/max-quota", "", "reference/getwebhookmaxquota"),
    operation!("getmessages", "Legacy", "Read messages by number", "GET", "/api/v1/getMessages/{target}", "", "reference/getmessages"),
    operation!("sendsessionfile", "Legacy", "Send session file", "POST", "/api/v1/sendSessionFile/{target}", "", "reference/sendsessionfile"),
    operation!("sendsessionfileviaurl", "Legacy", "Send session file by URL", "POST", "/api/v1/sendSessionFileViaUrl/{target}", "", "reference/sendsessionfileviaurl"),
    operation!("sendinteractivectaurlmessage", "Legacy", "Send link button", "POST", "/api/v1/sendInteractiveCtaUrlMessage", "", "reference/sendinteractivectaurlmessage"),
    operation!("createcustomsegment", "Legacy", "Create segment", "POST", "/api/v1/createCustomSegment", "", "reference/createcustomsegment"),
    operation!("senddirectsendmessage", "Legacy", "Send direct message", "POST", "/api/v1/sendDirectSendMessage/{whatsappNumber}", "", "reference/senddirectsendmessage"),
    operation!("senddirectsendmessages", "Legacy", "Send direct messages", "POST", "/api/v1/sendDirectSendMessages", "", "reference/senddirectsendmessages"),
    operation!("deletescheduledbroadcast", "Legacy", "Cancel scheduled broadcast", "DELETE", "/api/v1/broadcast/deleteScheduledBroadcast/{broadcastId}", "", "reference/deletescheduledbroadcast"),
    operation!("schedulebroadcast", "Legacy", "Schedule broadcast", "POST", "/api/v1/broadcast/scheduleBroadcast", "", "reference/schedulebroadcast"),
    operation!("sendorderdetails", "Legacy", "Send order details", "POST", "/api/v1/order_details", "", "reference/sendorderdetails"),
    operation!("sendorderdetailstemplate", "Legacy", "Send order details template", "POST", "/api/v1/order_details_template", "", "reference/sendorderdetailstemplate"),
    operation!("updateorderstatus", "Legacy", "Update order status", "POST", "/api/v1/order_status", "", "reference/updateorderstatus"),
    operation!("updateorderstatustemplate", "Legacy", "Update order status template", "POST", "/api/v1/order_status_template", "", "reference/updateorderstatustemplate"),
    operation!("sendcheckoutbuttontemplate", "Legacy", "Send checkout button", "POST", "/api/v1/checkout_button_template", "", "reference/sendcheckoutbuttontemplate"),
    operation!("getorderdetails", "Legacy", "Get order", "GET", "/api/v1/order_details/{referenceId}", "", "reference/getorderdetails"),
    operation!("getpaymentstatus", "Legacy", "Check payment", "GET", "/api/v1/payment_status/{referenceId}", "", "reference/getpaymentstatus"),
    operation!("getwhatsappphonenumbersv1", "Legacy", "List WhatsApp numbers", "GET", "/api/v1/whatsApp/phoneNumbers", "", "reference/getwhatsappphonenumbersv1"),
    operation!("getwhatsappphonenumbersv2", "Legacy", "List channel numbers", "GET", "/api/v2/whatsapp/phoneNumbers", "", "reference/getwhatsappphonenumbersv2"),
    operation!("getwhatsappphonenumberprofilev2", "Legacy", "Get number profile", "GET", "/api/v2/whatsapp/{wabaId}/{phoneNumber}/profile", "", "reference/getwhatsappphonenumberprofilev2"),
    operation!("createwebhookendpointv2", "Legacy", "Register webhook", "POST", "/api/v2/webhookEndpoints", "", "reference/createwebhookendpointv2"),
    operation!("getwhatsappbusinessaccountsv1", "Legacy", "List business accounts", "GET", "/api/v1/whatsApp/businessAccounts", "", "reference/getwhatsappbusinessaccountsv1"),
    operation!("deletewhatsapptemplatebynamev1", "Legacy", "Delete templates by name", "DELETE", "/api/v1/whatsApp/templates/{wabaId}/{name}", "", "reference/deletewhatsapptemplatebynamev1"),
    operation!("deletewhatsapptemplatebynameandlanguagev1", "Legacy", "Delete template language", "DELETE", "/api/v1/whatsApp/templates/{wabaId}/{name}/{language}", "", "reference/deletewhatsapptemplatebynameandlanguagev1"),
    operation!("getwhatsappmessagebylocalmessageidv1", "Legacy", "Look up local message", "GET", "/api/v1/whatsApp/messages/{phoneNumber}/{localMessageId}", "", "reference/getwhatsappmessagebylocalmessageidv1"),
    operation!("enable-auto-retry", "Legacy", "Enable broadcast retry", "POST", "/api/v1/broadcast/{broadcastId}/retry", "", "reference/enable-auto-retry"),
    operation!("updatesavedsegment", "Legacy", "Update segment", "PUT", "/api/v1/updateCustomSegment/{segmentId}", "", "reference/updatesavedsegment"),
    operation!("deletesavedsegment", "Legacy", "Delete segment", "POST", "/api/v1/deleteCustomSegment/{segmentId}", "", "reference/deletesavedsegment"),
    operation!("batchdeletesavedsegments", "Legacy", "Delete multiple segments", "POST", "/api/v1/deleteCustomSegments", "", "reference/batchdeletesavedsegments"),
    operation!("listsavedsegmentcontacts", "Legacy", "Read segment contacts", "POST", "/api/v1/getCustomSegmentContacts", "", "reference/listsavedsegmentcontacts"),
    operation!("schedulebroadcastfromsavedsegment", "Legacy", "Schedule segment broadcast", "POST", "/api/v1/scheduleBroadcastFromSegment", "", "reference/schedulebroadcastfromsavedsegment"),
    operation!("requestrecipientcontactinformation", "Legacy", "Request contact details", "POST", "/api/v1/sendInteractiveRequestContactInfoMessage", "", "reference/requestrecipientcontactinformation"),
    operation!("sendtemplatemessages", "Legacy", "Send template batch (v1)", "POST", "/api/v1/sendTemplateMessages", "", "v2.5/reference/sendtemplatemessages"),
    operation!("getmessagetemplates", "Legacy", "List templates (v1)", "GET", "/api/v1/getMessageTemplates", "", "v2.5/reference/getmessagetemplates"),
    operation!("getmessagetemplatesv2", "Legacy", "List templates (v2)", "GET", "/api/v2/getMessageTemplates", "", "v2.5/reference/getmessagetemplatesv2"),
    operation!("queryconversationswithoptimizedcount", "Conversations", "Search conversations with exact count", "POST", "/api/ext/v3/conversations/query/optimized", "", "reference/queryconversationswithoptimizedcount"),
    operation!("gettemplateperformance", "Broadcasts", "Template campaign performance", "POST", "/api/ext/v3/broadcasts/performance", "", "reference/gettemplateperformance"),
    operation!("sendtemplatemessagecsv", "Legacy", "Send template CSV", "POST", "/api/v1/sendTemplateMessageCSV", "template_name={template_name}&broadcast_name={broadcast_name}", "v2.5/reference/sendtemplatemessagecsv"),
    operation!("sendinteractivebuttonsmessage", "Legacy", "Send buttons", "POST", "/api/v1/sendInteractiveButtonsMessage", "", "v2.5/reference/sendinteractivebuttonsmessage"),
    operation!("sendinteractivelistmessage", "Legacy", "Send interactive list", "POST", "/api/v1/sendInteractiveListMessage", "", "v2.5/reference/sendinteractivelistmessage"),
    operation!("v2_sendtemplatemessage", "Legacy", "Send template message (v2)", "POST", "/api/v2/sendTemplateMessage", "whatsappNumber={whatsappNumber}", "v2.5/reference/v2_sendtemplatemessage"),
    operation!("v2_sendtemplatemessages", "Legacy", "Send template batch (v2)", "POST", "/api/v2/sendTemplateMessages", "", "v2.5/reference/v2_sendtemplatemessages"),
    operation!("getcontacts", "Legacy", "List contacts (v1)", "GET", "/api/v1/getContacts", "", "v2.5/reference/getcontacts"),
    operation!("updatecontactattributes", "Legacy", "Update contact attributes", "POST", "/api/v1/updateContactAttributes/{target}", "", "v2.5/reference/updatecontactattributes"),
    operation!("updatecontactattributesformulticontacts", "Legacy", "Update attributes in bulk", "POST", "/api/v1/updateContactAttributesForMultiContacts", "", "v2.5/reference/updatecontactattributesformulticontacts"),
    operation!("addcontact", "Legacy", "Add contact (v1)", "POST", "/api/v1/addContact/{whatsappNumber}", "", "v2.5/reference/addcontact"),
    operation!("getchatbots", "Legacy", "List chatbots (v1)", "GET", "/api/v1/chatbots", "", "v2.5/reference/getchatbots"),
    operation!("startchatbot", "Legacy", "Start chatbot (v1)", "POST", "/api/v1/chatbots/start", "chatbotId={chatbotId}", "v2.5/reference/startchatbot"),
    operation!("getmedia", "Legacy", "Download media", "GET", "/api/v1/getMedia", "fileName={fileName}", "v2.5/reference/getmedia"),
    operation!("assignoperator", "Legacy", "Assign operator (v1)", "POST", "/api/v1/assignOperator", "", "v2.5/reference/assignoperator"),
    operation!("assignteam", "Legacy", "Assign team (v1)", "POST", "/api/v1/assignTeam", "teams={teams}", "v2.5/reference/assignteam"),
    operation!("updatechatstatus", "Legacy", "Update chat status (v1)", "POST", "/api/v1/updateChatStatus", "", "v2.5/reference/updatechatstatus"),
];

pub fn find(method: &str, path: &str) -> Option<&'static Operation> {
    let path = path.trim_matches('/');
    // Prefer /contacts/count over /contacts/{target}, independent of catalog order.
    OPERATIONS
        .iter()
        .filter(|op| {
            if op.method != method {
                return false;
            }
            let mut actual = path.split('/');
            op.path[1..].split('/').all(|part| {
                actual.next().is_some_and(|s| {
                    !s.is_empty() && (part.starts_with('{') || part.eq_ignore_ascii_case(s))
                })
            }) && actual.next().is_none()
        })
        .min_by_key(|op| op.path.matches('{').count())
}

/// WATI V3 uses the workspace origin. Legacy operations include the configured
/// tenant segment. Preserve custom prefixes on self-hosted proxies.
pub fn base_for(mut base: Url, path: &str) -> Url {
    let prefix = base.path().trim_matches('/');
    if path
        .trim_start_matches('/')
        .get(..11)
        .is_some_and(|p| p.eq_ignore_ascii_case("api/ext/v3/"))
        && !prefix.is_empty()
        && prefix.bytes().all(|b| b.is_ascii_digit())
    {
        base.set_path("/");
    }
    base
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn catalog_matches_unique_methods_and_dynamic_paths() {
        let mut ids = std::collections::HashSet::new();
        for op in OPERATIONS {
            assert!(ids.insert(op.id));
            assert_eq!(find(op.method, op.path).unwrap().id, op.id);
        }
        assert_eq!(
            find("GET", "api/ext/v3/contacts/count").unwrap().id,
            "contacts_getcontactcount"
        );
        assert_eq!(
            find("POST", "api/V1/sendSessionMessage/12345/")
                .unwrap()
                .path,
            "/api/v1/sendSessionMessage/{target}"
        );
        assert!(find("GET", "api/v1/sendSessionMessage/12345").is_none());
        assert!(find("POST", "api/v1/sendSessionMessage/1/2").is_none());
    }
    #[test]
    fn tenant_path_is_only_for_legacy_requests() {
        let base = Url::parse("https://example.org/12345").unwrap();
        assert_eq!(
            base_for(base.clone(), "/api/ext/v3/messageTemplates").path(),
            "/"
        );
        assert_eq!(base_for(base.clone(), "/api/v1/whatsApp/templates"), base);
    }
}
