export const DEFAULT_APP_NAME = "<APPNAME>";
export const DEFAULT_APP_PASSWORD = "<APP-PASSWORD>";

export type DocLang = "curl" | "javascript" | "python";
export type HttpMethod = "GET" | "POST" | "PUT" | "PATCH" | "DELETE";

export type DocEndpoint = {
  id: string;
  group: string;
  name: string;
  method: HttpMethod;
  path: string;
  query?: string;
  description: string;
  body?: unknown;
  multipartHint?: string;
  notes?: string[];
  docsSlug?: string;
};

export type ServiceDocHeader = {
  name: string;
  value: string;
  required: boolean;
  note: string;
};

export type ServiceDocSpec = {
  slug: "wati" | "sarvam" | "openrouter" | "gemini" | "groq" | "unified";
  name: string;
  category: string;
  tagline: string;
  upstreamBaseUrl: string;
  authMode: "app_password" | "api_key";
  gatewayBaseTemplate: string;
  authSummary: string;
  headers: ServiceDocHeader[];
  rateLimitNotes: string[];
  endpoints: DocEndpoint[];
};

const WATI_ENDPOINTS: DocEndpoint[] = [
  {
    "id": "messagetemplate_sendtemplatemessages",
    "group": "Templates",
    "name": "Send template message",
    "method": "POST",
    "path": "/api/ext/v3/messageTemplates/send",
    "description": "Send template message via WATI (Templates). Upstream path: /api/ext/v3/messageTemplates/send",
    "docsSlug": "reference/messagetemplate_sendtemplatemessages",
    "body": {
      "template_name": "<approved_template>",
      "broadcast_name": "<APPNAME>",
      "recipients": [
        {
          "target": "<country_code_and_number>",
          "custom_params": [
            {
              "name": "name",
              "value": "<value>"
            }
          ]
        }
      ]
    }
  },
  {
    "id": "conversations_sendtext",
    "group": "Conversations",
    "name": "Send text message",
    "method": "POST",
    "path": "/api/ext/v3/conversations/messages/text",
    "description": "Send text message via WATI (Conversations). Upstream path: /api/ext/v3/conversations/messages/text",
    "docsSlug": "reference/conversations_sendtext",
    "body": {
      "target": "<active_conversation_target>",
      "text": "Hello from APIMAN!"
    }
  },
  {
    "id": "messagetemplate_getmessagetemplates",
    "group": "Templates",
    "name": "List templates",
    "method": "GET",
    "path": "/api/ext/v3/messageTemplates",
    "description": "List templates via WATI (Templates). Upstream path: /api/ext/v3/messageTemplates",
    "docsSlug": "reference/messagetemplate_getmessagetemplates",
    "query": "page_number=1&page_size=20"
  },
  {
    "id": "sendtemplatemessage",
    "group": "Legacy",
    "name": "Send template message (v1)",
    "method": "POST",
    "path": "/api/v1/sendTemplateMessage",
    "description": "Send template message (v1) via WATI (Legacy). Upstream path: /api/v1/sendTemplateMessage",
    "docsSlug": "v2.5/reference/sendtemplatemessage",
    "query": "whatsappNumber={whatsappNumber}",
    "body": {
      "template_name": "<approved_template>",
      "broadcast_name": "<APPNAME>",
      "parameters": [
        {
          "name": "name",
          "value": "<value>"
        }
      ]
    }
  },
  {
    "id": "sendsessionmessage",
    "group": "Legacy",
    "name": "Send session message",
    "method": "POST",
    "path": "/api/v1/sendSessionMessage/{target}",
    "description": "Send session message via WATI (Legacy). Upstream path: /api/v1/sendSessionMessage/{target}",
    "docsSlug": "reference/sendsessionmessage",
    "query": "messageText={messageText}"
  },
  {
    "id": "createwhatsapptemplatev1",
    "group": "Legacy",
    "name": "Create template",
    "method": "POST",
    "path": "/api/v1/whatsApp/templates",
    "description": "Create template via WATI (Legacy). Upstream path: /api/v1/whatsApp/templates",
    "docsSlug": "reference/createwhatsapptemplatev1"
  },
  {
    "id": "channels_getchannels",
    "group": "Channels",
    "name": "List channels",
    "method": "GET",
    "path": "/api/ext/v3/channels",
    "description": "List channels via WATI (Channels). Upstream path: /api/ext/v3/channels",
    "docsSlug": "reference/channels_getchannels",
    "query": "page_number=1&page_size=20"
  },
  {
    "id": "conversations_getmessagesbyconversationid",
    "group": "Conversations",
    "name": "Read conversation messages",
    "method": "GET",
    "path": "/api/ext/v3/conversations/{target}/messages",
    "description": "Read conversation messages via WATI (Conversations). Upstream path: /api/ext/v3/conversations/{target}/messages",
    "docsSlug": "reference/conversations_getmessagesbyconversationid",
    "query": "page_number=1&page_size=20"
  },
  {
    "id": "conversations_sendtypingindicator",
    "group": "Conversations",
    "name": "Show typing indicator",
    "method": "POST",
    "path": "/api/ext/v3/conversations/typingIndicator",
    "description": "Show typing indicator via WATI (Conversations). Upstream path: /api/ext/v3/conversations/typingIndicator",
    "docsSlug": "reference/conversations_sendtypingindicator",
    "body": {
      "target": "<active_conversation_target>"
    }
  },
  {
    "id": "conversations_sendfile",
    "group": "Conversations",
    "name": "Send file",
    "method": "POST",
    "path": "/api/ext/v3/conversations/messages/file",
    "description": "Send file via WATI (Conversations). Upstream path: /api/ext/v3/conversations/messages/file",
    "docsSlug": "reference/conversations_sendfile",
    "multipartHint": "file=@\"/path/to/file.pdf\" and target=<active_conversation_target>"
  },
  {
    "id": "conversations_sendfileviaurl",
    "group": "Conversations",
    "name": "Send file by URL",
    "method": "POST",
    "path": "/api/ext/v3/conversations/messages/fileViaUrl",
    "description": "Send file by URL via WATI (Conversations). Upstream path: /api/ext/v3/conversations/messages/fileViaUrl",
    "docsSlug": "reference/conversations_sendfileviaurl",
    "body": {
      "target": "<active_conversation_target>",
      "url": "https://example.com/document.pdf",
      "caption": "Here is your document"
    }
  },
  {
    "id": "conversations_getmediafilebymessageid",
    "group": "Conversations",
    "name": "Download message media",
    "method": "GET",
    "path": "/api/ext/v3/conversations/messages/file/{message_id}",
    "description": "Download message media via WATI (Conversations). Upstream path: /api/ext/v3/conversations/messages/file/{message_id}",
    "docsSlug": "reference/conversations_getmediafilebymessageid"
  },
  {
    "id": "conversations_assignconversationoperator",
    "group": "Conversations",
    "name": "Assign operator",
    "method": "PUT",
    "path": "/api/ext/v3/conversations/{target}/operator",
    "description": "Assign operator via WATI (Conversations). Upstream path: /api/ext/v3/conversations/{target}/operator",
    "docsSlug": "reference/conversations_assignconversationoperator",
    "body": {
      "operator_email": "agent@example.com"
    }
  },
  {
    "id": "conversations_updateconversationstatus",
    "group": "Conversations",
    "name": "Update conversation status",
    "method": "PUT",
    "path": "/api/ext/v3/conversations/{target}/status",
    "description": "Update conversation status via WATI (Conversations). Upstream path: /api/ext/v3/conversations/{target}/status",
    "docsSlug": "reference/conversations_updateconversationstatus",
    "body": {
      "status": "SOLVED"
    }
  },
  {
    "id": "conversations_sendinteractivemessage",
    "group": "Conversations",
    "name": "Send interactive message",
    "method": "POST",
    "path": "/api/ext/v3/conversations/messages/interactive",
    "description": "Send interactive message via WATI (Conversations). Upstream path: /api/ext/v3/conversations/messages/interactive",
    "docsSlug": "reference/conversations_sendinteractivemessage",
    "body": {
      "target": "<active_conversation_target>",
      "type": "button",
      "body": {
        "text": "Choose an option:"
      },
      "action": {
        "buttons": [
          {
            "type": "reply",
            "reply": {
              "id": "opt_1",
              "title": "Confirm"
            }
          },
          {
            "type": "reply",
            "reply": {
              "id": "opt_2",
              "title": "Cancel"
            }
          }
        ]
      }
    }
  },
  {
    "id": "addconversationtag",
    "group": "Conversations",
    "name": "Add tag",
    "method": "POST",
    "path": "/api/ext/v3/conversations/{target_conv}/tags",
    "description": "Add tag via WATI (Conversations). Upstream path: /api/ext/v3/conversations/{target_conv}/tags",
    "docsSlug": "reference/addconversationtag"
  },
  {
    "id": "removeconversationtag",
    "group": "Conversations",
    "name": "Remove tag",
    "method": "DELETE",
    "path": "/api/ext/v3/conversations/{target_conv}/tags/{tagName}",
    "description": "Remove tag via WATI (Conversations). Upstream path: /api/ext/v3/conversations/{target_conv}/tags/{tagName}",
    "docsSlug": "reference/removeconversationtag"
  },
  {
    "id": "conversations_listconversations",
    "group": "Conversations",
    "name": "List conversations",
    "method": "GET",
    "path": "/api/ext/v3/conversations",
    "description": "List conversations via WATI (Conversations). Upstream path: /api/ext/v3/conversations",
    "docsSlug": "reference/conversations_listconversations",
    "query": "page_number=1&page_size=20"
  },
  {
    "id": "conversationquery_queryconversations",
    "group": "Conversations",
    "name": "Search conversations",
    "method": "POST",
    "path": "/api/ext/v3/conversations/query",
    "description": "Search conversations via WATI (Conversations). Upstream path: /api/ext/v3/conversations/query",
    "docsSlug": "reference/conversationquery_queryconversations",
    "body": {
      "page_number": 1,
      "page_size": 20,
      "search": "<phone_or_name>"
    }
  },
  {
    "id": "conversationquery_getconversationscan",
    "group": "Conversations",
    "name": "Check scan",
    "method": "GET",
    "path": "/api/ext/v3/conversations/scans/{scanId}",
    "description": "Check scan via WATI (Conversations). Upstream path: /api/ext/v3/conversations/scans/{scanId}",
    "docsSlug": "reference/conversationquery_getconversationscan"
  },
  {
    "id": "conversationquery_getconversationscanresults",
    "group": "Conversations",
    "name": "Read scan results",
    "method": "GET",
    "path": "/api/ext/v3/conversations/scans/{scanId}/results",
    "description": "Read scan results via WATI (Conversations). Upstream path: /api/ext/v3/conversations/scans/{scanId}/results",
    "docsSlug": "reference/conversationquery_getconversationscanresults"
  },
  {
    "id": "conversationquery_cancelconversationscan",
    "group": "Conversations",
    "name": "Cancel scan",
    "method": "POST",
    "path": "/api/ext/v3/conversations/scans/{scanId}/cancel",
    "description": "Cancel scan via WATI (Conversations). Upstream path: /api/ext/v3/conversations/scans/{scanId}/cancel",
    "docsSlug": "reference/conversationquery_cancelconversationscan"
  },
  {
    "id": "contacts_addcontact",
    "group": "Contacts",
    "name": "Add contact",
    "method": "POST",
    "path": "/api/ext/v3/contacts",
    "description": "Add contact via WATI (Contacts). Upstream path: /api/ext/v3/contacts",
    "docsSlug": "reference/contacts_addcontact",
    "body": {
      "name": "Patient Name",
      "whatsapp_number": "<country_code_and_number>",
      "custom_params": [
        {
          "name": "source",
          "value": "apiman"
        }
      ]
    }
  },
  {
    "id": "contacts_getcontactlist",
    "group": "Contacts",
    "name": "List contacts",
    "method": "GET",
    "path": "/api/ext/v3/contacts",
    "description": "List contacts via WATI (Contacts). Upstream path: /api/ext/v3/contacts",
    "docsSlug": "reference/contacts_getcontactlist",
    "query": "page_number=1&page_size=20"
  },
  {
    "id": "contacts_updatecontactlist",
    "group": "Contacts",
    "name": "Update contacts",
    "method": "PUT",
    "path": "/api/ext/v3/contacts",
    "description": "Update contacts via WATI (Contacts). Upstream path: /api/ext/v3/contacts",
    "docsSlug": "reference/contacts_updatecontactlist",
    "body": {
      "contacts": [
        {
          "whatsapp_number": "<country_code_and_number>",
          "custom_params": [
            {
              "name": "city",
              "value": "Chennai"
            }
          ]
        }
      ]
    }
  },
  {
    "id": "contacts_getcontactdetail",
    "group": "Contacts",
    "name": "Get contact",
    "method": "GET",
    "path": "/api/ext/v3/contacts/{target}",
    "description": "Get contact via WATI (Contacts). Upstream path: /api/ext/v3/contacts/{target}",
    "docsSlug": "reference/contacts_getcontactdetail"
  },
  {
    "id": "contacts_assignteamtocontact",
    "group": "Contacts",
    "name": "Assign contact to teams",
    "method": "PUT",
    "path": "/api/ext/v3/contacts/teams",
    "description": "Assign contact to teams via WATI (Contacts). Upstream path: /api/ext/v3/contacts/teams",
    "docsSlug": "reference/contacts_assignteamtocontact"
  },
  {
    "id": "contacts_getcontactcount",
    "group": "Contacts",
    "name": "Count contacts",
    "method": "GET",
    "path": "/api/ext/v3/contacts/count",
    "description": "Count contacts via WATI (Contacts). Upstream path: /api/ext/v3/contacts/count",
    "docsSlug": "reference/contacts_getcontactcount"
  },
  {
    "id": "deletecontact",
    "group": "Contacts",
    "name": "Delete contact",
    "method": "DELETE",
    "path": "/api/ext/v3/contacts/{target}",
    "description": "Delete contact via WATI (Contacts). Upstream path: /api/ext/v3/contacts/{target}",
    "docsSlug": "reference/deletecontact"
  },
  {
    "id": "messagetemplate_getmessagetemplate",
    "group": "Templates",
    "name": "Get template",
    "method": "GET",
    "path": "/api/ext/v3/messageTemplates/{template_id}",
    "description": "Get template via WATI (Templates). Upstream path: /api/ext/v3/messageTemplates/{template_id}",
    "docsSlug": "reference/messagetemplate_getmessagetemplate"
  },
  {
    "id": "messagetemplate_scheduletemplatemessages",
    "group": "Templates",
    "name": "Schedule template messages",
    "method": "POST",
    "path": "/api/ext/v3/messageTemplates/schedule",
    "description": "Schedule template messages via WATI (Templates). Upstream path: /api/ext/v3/messageTemplates/schedule",
    "docsSlug": "reference/messagetemplate_scheduletemplatemessages",
    "body": {
      "template_name": "<approved_template>",
      "broadcast_name": "<APPNAME>-scheduled",
      "scheduled_at": "2026-12-20T09:00:00Z",
      "recipients": [
        {
          "target": "<country_code_and_number>",
          "custom_params": []
        }
      ]
    }
  },
  {
    "id": "campaigns_getbroadcasts",
    "group": "Broadcasts",
    "name": "List campaigns",
    "method": "GET",
    "path": "/api/ext/v3/broadcasts",
    "description": "List campaigns via WATI (Broadcasts). Upstream path: /api/ext/v3/broadcasts",
    "docsSlug": "reference/campaigns_getbroadcasts",
    "query": "page_number=1&page_size=20"
  },
  {
    "id": "campaigns_getbroadcast",
    "group": "Broadcasts",
    "name": "Get campaign",
    "method": "GET",
    "path": "/api/ext/v3/broadcasts/{broadcast_id}",
    "description": "Get campaign via WATI (Broadcasts). Upstream path: /api/ext/v3/broadcasts/{broadcast_id}",
    "docsSlug": "reference/campaigns_getbroadcast"
  },
  {
    "id": "campaigns_getbroadcastrecipients",
    "group": "Broadcasts",
    "name": "List campaign recipients",
    "method": "GET",
    "path": "/api/ext/v3/broadcasts/{broadcast_id}/recipients",
    "description": "List campaign recipients via WATI (Broadcasts). Upstream path: /api/ext/v3/broadcasts/{broadcast_id}/recipients",
    "docsSlug": "reference/campaigns_getbroadcastrecipients",
    "query": "page_number=1&page_size=20"
  },
  {
    "id": "campaigns_getbroadcastsoverview",
    "group": "Broadcasts",
    "name": "Campaign overview",
    "method": "GET",
    "path": "/api/ext/v3/broadcasts/overview",
    "description": "Campaign overview via WATI (Broadcasts). Upstream path: /api/ext/v3/broadcasts/overview",
    "docsSlug": "reference/campaigns_getbroadcastsoverview",
    "query": "date_from={date_from}&date_to={date_to}"
  },
  {
    "id": "estimatebroadcastcost",
    "group": "Broadcasts",
    "name": "Estimate broadcast cost",
    "method": "POST",
    "path": "/api/ext/v3/broadcasts/estimate-cost",
    "description": "Estimate broadcast cost via WATI (Broadcasts). Upstream path: /api/ext/v3/broadcasts/estimate-cost",
    "docsSlug": "reference/estimatebroadcastcost"
  },
  {
    "id": "calls_getcalllogs",
    "group": "Calls",
    "name": "List calls",
    "method": "GET",
    "path": "/api/ext/v3/calls",
    "description": "List calls via WATI (Calls). Upstream path: /api/ext/v3/calls",
    "docsSlug": "reference/calls_getcalllogs"
  },
  {
    "id": "calls_getcallrecording",
    "group": "Calls",
    "name": "Get recording",
    "method": "GET",
    "path": "/api/ext/v3/calls/{call_id}/recording",
    "description": "Get recording via WATI (Calls). Upstream path: /api/ext/v3/calls/{call_id}/recording",
    "docsSlug": "reference/calls_getcallrecording"
  },
  {
    "id": "calls_getcalltranscript",
    "group": "Calls",
    "name": "Get transcript",
    "method": "GET",
    "path": "/api/ext/v3/calls/{call_id}/transcript",
    "description": "Get transcript via WATI (Calls). Upstream path: /api/ext/v3/calls/{call_id}/transcript",
    "docsSlug": "reference/calls_getcalltranscript"
  },
  {
    "id": "calls_getcallsummary",
    "group": "Calls",
    "name": "Get call summary",
    "method": "GET",
    "path": "/api/ext/v3/calls/{call_id}/summary",
    "description": "Get call summary via WATI (Calls). Upstream path: /api/ext/v3/calls/{call_id}/summary",
    "docsSlug": "reference/calls_getcallsummary"
  },
  {
    "id": "calls_getbatchrecordings",
    "group": "Calls",
    "name": "Get recordings in bulk",
    "method": "POST",
    "path": "/api/ext/v3/calls/batch/recordings",
    "description": "Get recordings in bulk via WATI (Calls). Upstream path: /api/ext/v3/calls/batch/recordings",
    "docsSlug": "reference/calls_getbatchrecordings"
  },
  {
    "id": "calls_getbatchtranscripts",
    "group": "Calls",
    "name": "Get transcripts in bulk",
    "method": "POST",
    "path": "/api/ext/v3/calls/batch/transcripts",
    "description": "Get transcripts in bulk via WATI (Calls). Upstream path: /api/ext/v3/calls/batch/transcripts",
    "docsSlug": "reference/calls_getbatchtranscripts"
  },
  {
    "id": "calls_getbatchsummaries",
    "group": "Calls",
    "name": "Get summaries in bulk",
    "method": "POST",
    "path": "/api/ext/v3/calls/batch/summaries",
    "description": "Get summaries in bulk via WATI (Calls). Upstream path: /api/ext/v3/calls/batch/summaries",
    "docsSlug": "reference/calls_getbatchsummaries"
  },
  {
    "id": "getcallpermissions",
    "group": "Calls",
    "name": "Check calling permission",
    "method": "GET",
    "path": "/api/ext/v3/calls/permissions",
    "description": "Check calling permission via WATI (Calls). Upstream path: /api/ext/v3/calls/permissions",
    "docsSlug": "reference/getcallpermissions",
    "query": "business_phone_number={business_phone_number}"
  },
  {
    "id": "requestcallpermission",
    "group": "Calls",
    "name": "Request calling permission",
    "method": "POST",
    "path": "/api/ext/v3/calls/permissions/requests",
    "description": "Request calling permission via WATI (Calls). Upstream path: /api/ext/v3/calls/permissions/requests",
    "docsSlug": "reference/requestcallpermission"
  },
  {
    "id": "acceptcall",
    "group": "Calls",
    "name": "Answer call",
    "method": "POST",
    "path": "/api/ext/v3/calls/{call_id}/accept",
    "description": "Answer call via WATI (Calls). Upstream path: /api/ext/v3/calls/{call_id}/accept",
    "docsSlug": "reference/acceptcall"
  },
  {
    "id": "rejectcall",
    "group": "Calls",
    "name": "Reject call",
    "method": "POST",
    "path": "/api/ext/v3/calls/{call_id}/reject",
    "description": "Reject call via WATI (Calls). Upstream path: /api/ext/v3/calls/{call_id}/reject",
    "docsSlug": "reference/rejectcall"
  },
  {
    "id": "hangupcall",
    "group": "Calls",
    "name": "End call",
    "method": "POST",
    "path": "/api/ext/v3/calls/{call_id}/hangup",
    "description": "End call via WATI (Calls). Upstream path: /api/ext/v3/calls/{call_id}/hangup",
    "docsSlug": "reference/hangupcall"
  },
  {
    "id": "getcallstate",
    "group": "Calls",
    "name": "Check call state",
    "method": "GET",
    "path": "/api/ext/v3/calls/{call_id}/state",
    "description": "Check call state via WATI (Calls). Upstream path: /api/ext/v3/calls/{call_id}/state",
    "docsSlug": "reference/getcallstate"
  },
  {
    "id": "listcalltransfertargets",
    "group": "Calls",
    "name": "List transfer targets",
    "method": "GET",
    "path": "/api/ext/v3/calls/{call_id}/transfer-targets",
    "description": "List transfer targets via WATI (Calls). Upstream path: /api/ext/v3/calls/{call_id}/transfer-targets",
    "docsSlug": "reference/listcalltransfertargets"
  },
  {
    "id": "createcalltransfer",
    "group": "Calls",
    "name": "Transfer call",
    "method": "POST",
    "path": "/api/ext/v3/calls/{call_id}/transfers",
    "description": "Transfer call via WATI (Calls). Upstream path: /api/ext/v3/calls/{call_id}/transfers",
    "docsSlug": "reference/createcalltransfer"
  },
  {
    "id": "getcalltransfer",
    "group": "Calls",
    "name": "Get transfer",
    "method": "GET",
    "path": "/api/ext/v3/calls/{call_id}/transfers/{transfer_id}",
    "description": "Get transfer via WATI (Calls). Upstream path: /api/ext/v3/calls/{call_id}/transfers/{transfer_id}",
    "docsSlug": "reference/getcalltransfer"
  },
  {
    "id": "getinboundcallrouting",
    "group": "Calls",
    "name": "Get inbound routing",
    "method": "GET",
    "path": "/api/ext/v3/calls/inbound-routing",
    "description": "Get inbound routing via WATI (Calls). Upstream path: /api/ext/v3/calls/inbound-routing",
    "docsSlug": "reference/getinboundcallrouting",
    "query": "business_phone_number={business_phone_number}"
  },
  {
    "id": "setcallagentroutingenabled",
    "group": "Calls",
    "name": "Set agent routing",
    "method": "PATCH",
    "path": "/api/ext/v3/calls/inbound-routing/agent",
    "description": "Set agent routing via WATI (Calls). Upstream path: /api/ext/v3/calls/inbound-routing/agent",
    "docsSlug": "reference/setcallagentroutingenabled",
    "query": "business_phone_number={business_phone_number}"
  },
  {
    "id": "setcallcontactownerroutingenabled",
    "group": "Calls",
    "name": "Set contact owner routing",
    "method": "PATCH",
    "path": "/api/ext/v3/calls/inbound-routing/contact-owner",
    "description": "Set contact owner routing via WATI (Calls). Upstream path: /api/ext/v3/calls/inbound-routing/contact-owner",
    "docsSlug": "reference/setcallcontactownerroutingenabled"
  },
  {
    "id": "setinboundcallruleenabled",
    "group": "Calls",
    "name": "Set routing rule",
    "method": "PATCH",
    "path": "/api/ext/v3/calls/inbound-routing/rules/{rule_id}",
    "description": "Set routing rule via WATI (Calls). Upstream path: /api/ext/v3/calls/inbound-routing/rules/{rule_id}",
    "docsSlug": "reference/setinboundcallruleenabled"
  },
  {
    "id": "chatbots_getchatbotlist",
    "group": "Chatbots",
    "name": "List chatbots",
    "method": "GET",
    "path": "/api/ext/v3/chatbots",
    "description": "List chatbots via WATI (Chatbots). Upstream path: /api/ext/v3/chatbots",
    "docsSlug": "reference/chatbots_getchatbotlist",
    "query": "page_number=1&page_size=20"
  },
  {
    "id": "chatbots_startchatbot",
    "group": "Chatbots",
    "name": "Start chatbot",
    "method": "POST",
    "path": "/api/ext/v3/chatbots/start",
    "description": "Start chatbot via WATI (Chatbots). Upstream path: /api/ext/v3/chatbots/start",
    "docsSlug": "reference/chatbots_startchatbot",
    "body": {
      "target": "<active_conversation_target>",
      "chatbot_id": "<chatbot_id>"
    }
  },
  {
    "id": "salesanalytics_getsalespipeline",
    "group": "Sales Analytics",
    "name": "Get sales pipeline",
    "method": "POST",
    "path": "/api/ext/v3/salesAnalytics/pipeline",
    "description": "Get sales pipeline via WATI (Sales Analytics). Upstream path: /api/ext/v3/salesAnalytics/pipeline",
    "docsSlug": "reference/salesanalytics_getsalespipeline"
  },
  {
    "id": "salesanalytics_getleadstages",
    "group": "Sales Analytics",
    "name": "List lead stages",
    "method": "GET",
    "path": "/api/ext/v3/salesAnalytics/leadStages",
    "description": "List lead stages via WATI (Sales Analytics). Upstream path: /api/ext/v3/salesAnalytics/leadStages",
    "docsSlug": "reference/salesanalytics_getleadstages"
  },
  {
    "id": "getaccountcredits",
    "group": "Account",
    "name": "Get account credits",
    "method": "GET",
    "path": "/api/ext/v3/account/credits",
    "description": "Get account credits via WATI (Account). Upstream path: /api/ext/v3/account/credits",
    "docsSlug": "reference/getaccountcredits"
  },
  {
    "id": "listsegments",
    "group": "Segments",
    "name": "List segments",
    "method": "GET",
    "path": "/api/ext/v3/segments",
    "description": "List segments via WATI (Segments). Upstream path: /api/ext/v3/segments",
    "docsSlug": "reference/listsegments"
  },
  {
    "id": "getsegment",
    "group": "Segments",
    "name": "Get segment",
    "method": "GET",
    "path": "/api/ext/v3/segments/{segmentId}",
    "description": "Get segment via WATI (Segments). Upstream path: /api/ext/v3/segments/{segmentId}",
    "docsSlug": "reference/getsegment"
  },
  {
    "id": "evaluatesegment",
    "group": "Segments",
    "name": "Evaluate filters",
    "method": "POST",
    "path": "/api/ext/v3/segments/evaluate",
    "description": "Evaluate filters via WATI (Segments). Upstream path: /api/ext/v3/segments/evaluate",
    "docsSlug": "reference/evaluatesegment"
  },
  {
    "id": "listwebhooks",
    "group": "Webhooks",
    "name": "List webhooks",
    "method": "GET",
    "path": "/api/ext/v3/webhooks",
    "description": "List webhooks via WATI (Webhooks). Upstream path: /api/ext/v3/webhooks",
    "docsSlug": "reference/listwebhooks"
  },
  {
    "id": "getwebhook",
    "group": "Webhooks",
    "name": "Get webhook",
    "method": "GET",
    "path": "/api/ext/v3/webhooks/{id}",
    "description": "Get webhook via WATI (Webhooks). Upstream path: /api/ext/v3/webhooks/{id}",
    "docsSlug": "reference/getwebhook"
  },
  {
    "id": "updatewebhook",
    "group": "Webhooks",
    "name": "Update webhook",
    "method": "PUT",
    "path": "/api/ext/v3/webhooks/{id}",
    "description": "Update webhook via WATI (Webhooks). Upstream path: /api/ext/v3/webhooks/{id}",
    "docsSlug": "reference/updatewebhook"
  },
  {
    "id": "deletewebhook",
    "group": "Webhooks",
    "name": "Delete webhook",
    "method": "DELETE",
    "path": "/api/ext/v3/webhooks/{id}",
    "description": "Delete webhook via WATI (Webhooks). Upstream path: /api/ext/v3/webhooks/{id}",
    "docsSlug": "reference/deletewebhook"
  },
  {
    "id": "listwebhookeventtypes",
    "group": "Webhooks",
    "name": "List event types",
    "method": "GET",
    "path": "/api/ext/v3/webhooks/event-types",
    "description": "List event types via WATI (Webhooks). Upstream path: /api/ext/v3/webhooks/event-types",
    "docsSlug": "reference/listwebhookeventtypes"
  },
  {
    "id": "createwebhooks",
    "group": "Webhooks",
    "name": "Create webhooks",
    "method": "POST",
    "path": "/api/ext/v3/webhooks",
    "description": "Create webhooks via WATI (Webhooks). Upstream path: /api/ext/v3/webhooks",
    "docsSlug": "reference/createwebhooks",
    "body": {
      "url": "https://your-app.example.com/wati/webhook",
      "status": 1,
      "eventTypes": [
        "message",
        "templateMessageSent"
      ]
    }
  },
  {
    "id": "testwebhook",
    "group": "Webhooks",
    "name": "Test webhook",
    "method": "POST",
    "path": "/api/ext/v3/webhooks/test",
    "description": "Test webhook via WATI (Webhooks). Upstream path: /api/ext/v3/webhooks/test",
    "docsSlug": "reference/testwebhook"
  },
  {
    "id": "getwebhooklogs",
    "group": "Webhooks",
    "name": "List deliveries",
    "method": "GET",
    "path": "/api/ext/v3/webhooks/logs",
    "description": "List deliveries via WATI (Webhooks). Upstream path: /api/ext/v3/webhooks/logs",
    "docsSlug": "reference/getwebhooklogs",
    "query": "from={from}&to={to}"
  },
  {
    "id": "getwebhookmaxquota",
    "group": "Webhooks",
    "name": "Get webhook quota",
    "method": "GET",
    "path": "/api/ext/v3/webhooks/max-quota",
    "description": "Get webhook quota via WATI (Webhooks). Upstream path: /api/ext/v3/webhooks/max-quota",
    "docsSlug": "reference/getwebhookmaxquota"
  },
  {
    "id": "getmessages",
    "group": "Legacy",
    "name": "Read messages by number",
    "method": "GET",
    "path": "/api/v1/getMessages/{target}",
    "description": "Read messages by number via WATI (Legacy). Upstream path: /api/v1/getMessages/{target}",
    "docsSlug": "reference/getmessages"
  },
  {
    "id": "sendsessionfile",
    "group": "Legacy",
    "name": "Send session file",
    "method": "POST",
    "path": "/api/v1/sendSessionFile/{target}",
    "description": "Send session file via WATI (Legacy). Upstream path: /api/v1/sendSessionFile/{target}",
    "docsSlug": "reference/sendsessionfile",
    "multipartHint": "file=@\"/path/to/file.pdf\""
  },
  {
    "id": "sendsessionfileviaurl",
    "group": "Legacy",
    "name": "Send session file by URL",
    "method": "POST",
    "path": "/api/v1/sendSessionFileViaUrl/{target}",
    "description": "Send session file by URL via WATI (Legacy). Upstream path: /api/v1/sendSessionFileViaUrl/{target}",
    "docsSlug": "reference/sendsessionfileviaurl"
  },
  {
    "id": "sendinteractivectaurlmessage",
    "group": "Legacy",
    "name": "Send link button",
    "method": "POST",
    "path": "/api/v1/sendInteractiveCtaUrlMessage",
    "description": "Send link button via WATI (Legacy). Upstream path: /api/v1/sendInteractiveCtaUrlMessage",
    "docsSlug": "reference/sendinteractivectaurlmessage"
  },
  {
    "id": "createcustomsegment",
    "group": "Legacy",
    "name": "Create segment",
    "method": "POST",
    "path": "/api/v1/createCustomSegment",
    "description": "Create segment via WATI (Legacy). Upstream path: /api/v1/createCustomSegment",
    "docsSlug": "reference/createcustomsegment"
  },
  {
    "id": "senddirectsendmessage",
    "group": "Legacy",
    "name": "Send direct message",
    "method": "POST",
    "path": "/api/v1/sendDirectSendMessage/{whatsappNumber}",
    "description": "Send direct message via WATI (Legacy). Upstream path: /api/v1/sendDirectSendMessage/{whatsappNumber}",
    "docsSlug": "reference/senddirectsendmessage"
  },
  {
    "id": "senddirectsendmessages",
    "group": "Legacy",
    "name": "Send direct messages",
    "method": "POST",
    "path": "/api/v1/sendDirectSendMessages",
    "description": "Send direct messages via WATI (Legacy). Upstream path: /api/v1/sendDirectSendMessages",
    "docsSlug": "reference/senddirectsendmessages"
  },
  {
    "id": "deletescheduledbroadcast",
    "group": "Legacy",
    "name": "Cancel scheduled broadcast",
    "method": "DELETE",
    "path": "/api/v1/broadcast/deleteScheduledBroadcast/{broadcastId}",
    "description": "Cancel scheduled broadcast via WATI (Legacy). Upstream path: /api/v1/broadcast/deleteScheduledBroadcast/{broadcastId}",
    "docsSlug": "reference/deletescheduledbroadcast"
  },
  {
    "id": "schedulebroadcast",
    "group": "Legacy",
    "name": "Schedule broadcast",
    "method": "POST",
    "path": "/api/v1/broadcast/scheduleBroadcast",
    "description": "Schedule broadcast via WATI (Legacy). Upstream path: /api/v1/broadcast/scheduleBroadcast",
    "docsSlug": "reference/schedulebroadcast"
  },
  {
    "id": "sendorderdetails",
    "group": "Legacy",
    "name": "Send order details",
    "method": "POST",
    "path": "/api/v1/order_details",
    "description": "Send order details via WATI (Legacy). Upstream path: /api/v1/order_details",
    "docsSlug": "reference/sendorderdetails"
  },
  {
    "id": "sendorderdetailstemplate",
    "group": "Legacy",
    "name": "Send order details template",
    "method": "POST",
    "path": "/api/v1/order_details_template",
    "description": "Send order details template via WATI (Legacy). Upstream path: /api/v1/order_details_template",
    "docsSlug": "reference/sendorderdetailstemplate"
  },
  {
    "id": "updateorderstatus",
    "group": "Legacy",
    "name": "Update order status",
    "method": "POST",
    "path": "/api/v1/order_status",
    "description": "Update order status via WATI (Legacy). Upstream path: /api/v1/order_status",
    "docsSlug": "reference/updateorderstatus"
  },
  {
    "id": "updateorderstatustemplate",
    "group": "Legacy",
    "name": "Update order status template",
    "method": "POST",
    "path": "/api/v1/order_status_template",
    "description": "Update order status template via WATI (Legacy). Upstream path: /api/v1/order_status_template",
    "docsSlug": "reference/updateorderstatustemplate"
  },
  {
    "id": "sendcheckoutbuttontemplate",
    "group": "Legacy",
    "name": "Send checkout button",
    "method": "POST",
    "path": "/api/v1/checkout_button_template",
    "description": "Send checkout button via WATI (Legacy). Upstream path: /api/v1/checkout_button_template",
    "docsSlug": "reference/sendcheckoutbuttontemplate"
  },
  {
    "id": "getorderdetails",
    "group": "Legacy",
    "name": "Get order",
    "method": "GET",
    "path": "/api/v1/order_details/{referenceId}",
    "description": "Get order via WATI (Legacy). Upstream path: /api/v1/order_details/{referenceId}",
    "docsSlug": "reference/getorderdetails"
  },
  {
    "id": "getpaymentstatus",
    "group": "Legacy",
    "name": "Check payment",
    "method": "GET",
    "path": "/api/v1/payment_status/{referenceId}",
    "description": "Check payment via WATI (Legacy). Upstream path: /api/v1/payment_status/{referenceId}",
    "docsSlug": "reference/getpaymentstatus"
  },
  {
    "id": "getwhatsappphonenumbersv1",
    "group": "Legacy",
    "name": "List WhatsApp numbers",
    "method": "GET",
    "path": "/api/v1/whatsApp/phoneNumbers",
    "description": "List WhatsApp numbers via WATI (Legacy). Upstream path: /api/v1/whatsApp/phoneNumbers",
    "docsSlug": "reference/getwhatsappphonenumbersv1"
  },
  {
    "id": "getwhatsappphonenumbersv2",
    "group": "Legacy",
    "name": "List channel numbers",
    "method": "GET",
    "path": "/api/v2/whatsapp/phoneNumbers",
    "description": "List channel numbers via WATI (Legacy). Upstream path: /api/v2/whatsapp/phoneNumbers",
    "docsSlug": "reference/getwhatsappphonenumbersv2"
  },
  {
    "id": "getwhatsappphonenumberprofilev2",
    "group": "Legacy",
    "name": "Get number profile",
    "method": "GET",
    "path": "/api/v2/whatsapp/{wabaId}/{phoneNumber}/profile",
    "description": "Get number profile via WATI (Legacy). Upstream path: /api/v2/whatsapp/{wabaId}/{phoneNumber}/profile",
    "docsSlug": "reference/getwhatsappphonenumberprofilev2"
  },
  {
    "id": "createwebhookendpointv2",
    "group": "Legacy",
    "name": "Register webhook",
    "method": "POST",
    "path": "/api/v2/webhookEndpoints",
    "description": "Register webhook via WATI (Legacy). Upstream path: /api/v2/webhookEndpoints",
    "docsSlug": "reference/createwebhookendpointv2"
  },
  {
    "id": "getwhatsappbusinessaccountsv1",
    "group": "Legacy",
    "name": "List business accounts",
    "method": "GET",
    "path": "/api/v1/whatsApp/businessAccounts",
    "description": "List business accounts via WATI (Legacy). Upstream path: /api/v1/whatsApp/businessAccounts",
    "docsSlug": "reference/getwhatsappbusinessaccountsv1"
  },
  {
    "id": "deletewhatsapptemplatebynamev1",
    "group": "Legacy",
    "name": "Delete templates by name",
    "method": "DELETE",
    "path": "/api/v1/whatsApp/templates/{wabaId}/{name}",
    "description": "Delete templates by name via WATI (Legacy). Upstream path: /api/v1/whatsApp/templates/{wabaId}/{name}",
    "docsSlug": "reference/deletewhatsapptemplatebynamev1"
  },
  {
    "id": "deletewhatsapptemplatebynameandlanguagev1",
    "group": "Legacy",
    "name": "Delete template language",
    "method": "DELETE",
    "path": "/api/v1/whatsApp/templates/{wabaId}/{name}/{language}",
    "description": "Delete template language via WATI (Legacy). Upstream path: /api/v1/whatsApp/templates/{wabaId}/{name}/{language}",
    "docsSlug": "reference/deletewhatsapptemplatebynameandlanguagev1"
  },
  {
    "id": "getwhatsappmessagebylocalmessageidv1",
    "group": "Legacy",
    "name": "Look up local message",
    "method": "GET",
    "path": "/api/v1/whatsApp/messages/{phoneNumber}/{localMessageId}",
    "description": "Look up local message via WATI (Legacy). Upstream path: /api/v1/whatsApp/messages/{phoneNumber}/{localMessageId}",
    "docsSlug": "reference/getwhatsappmessagebylocalmessageidv1"
  },
  {
    "id": "enable-auto-retry",
    "group": "Legacy",
    "name": "Enable broadcast retry",
    "method": "POST",
    "path": "/api/v1/broadcast/{broadcastId}/retry",
    "description": "Enable broadcast retry via WATI (Legacy). Upstream path: /api/v1/broadcast/{broadcastId}/retry",
    "docsSlug": "reference/enable-auto-retry"
  },
  {
    "id": "updatesavedsegment",
    "group": "Legacy",
    "name": "Update segment",
    "method": "PUT",
    "path": "/api/v1/updateCustomSegment/{segmentId}",
    "description": "Update segment via WATI (Legacy). Upstream path: /api/v1/updateCustomSegment/{segmentId}",
    "docsSlug": "reference/updatesavedsegment"
  },
  {
    "id": "deletesavedsegment",
    "group": "Legacy",
    "name": "Delete segment",
    "method": "POST",
    "path": "/api/v1/deleteCustomSegment/{segmentId}",
    "description": "Delete segment via WATI (Legacy). Upstream path: /api/v1/deleteCustomSegment/{segmentId}",
    "docsSlug": "reference/deletesavedsegment"
  },
  {
    "id": "batchdeletesavedsegments",
    "group": "Legacy",
    "name": "Delete multiple segments",
    "method": "POST",
    "path": "/api/v1/deleteCustomSegments",
    "description": "Delete multiple segments via WATI (Legacy). Upstream path: /api/v1/deleteCustomSegments",
    "docsSlug": "reference/batchdeletesavedsegments"
  },
  {
    "id": "listsavedsegmentcontacts",
    "group": "Legacy",
    "name": "Read segment contacts",
    "method": "POST",
    "path": "/api/v1/getCustomSegmentContacts",
    "description": "Read segment contacts via WATI (Legacy). Upstream path: /api/v1/getCustomSegmentContacts",
    "docsSlug": "reference/listsavedsegmentcontacts"
  },
  {
    "id": "schedulebroadcastfromsavedsegment",
    "group": "Legacy",
    "name": "Schedule segment broadcast",
    "method": "POST",
    "path": "/api/v1/scheduleBroadcastFromSegment",
    "description": "Schedule segment broadcast via WATI (Legacy). Upstream path: /api/v1/scheduleBroadcastFromSegment",
    "docsSlug": "reference/schedulebroadcastfromsavedsegment"
  },
  {
    "id": "requestrecipientcontactinformation",
    "group": "Legacy",
    "name": "Request contact details",
    "method": "POST",
    "path": "/api/v1/sendInteractiveRequestContactInfoMessage",
    "description": "Request contact details via WATI (Legacy). Upstream path: /api/v1/sendInteractiveRequestContactInfoMessage",
    "docsSlug": "reference/requestrecipientcontactinformation"
  },
  {
    "id": "sendtemplatemessages",
    "group": "Legacy",
    "name": "Send template batch (v1)",
    "method": "POST",
    "path": "/api/v1/sendTemplateMessages",
    "description": "Send template batch (v1) via WATI (Legacy). Upstream path: /api/v1/sendTemplateMessages",
    "docsSlug": "v2.5/reference/sendtemplatemessages",
    "body": {
      "template_name": "<approved_template>",
      "broadcast_name": "<APPNAME>",
      "receivers": [
        {
          "whatsappNumber": "<country_code_and_number>",
          "customParams": [
            {
              "name": "name",
              "value": "<value>"
            }
          ]
        }
      ]
    }
  },
  {
    "id": "getmessagetemplates",
    "group": "Legacy",
    "name": "List templates (v1)",
    "method": "GET",
    "path": "/api/v1/getMessageTemplates",
    "description": "List templates (v1) via WATI (Legacy). Upstream path: /api/v1/getMessageTemplates",
    "docsSlug": "v2.5/reference/getmessagetemplates"
  },
  {
    "id": "getmessagetemplatesv2",
    "group": "Legacy",
    "name": "List templates (v2)",
    "method": "GET",
    "path": "/api/v2/getMessageTemplates",
    "description": "List templates (v2) via WATI (Legacy). Upstream path: /api/v2/getMessageTemplates",
    "docsSlug": "v2.5/reference/getmessagetemplatesv2"
  },
  {
    "id": "queryconversationswithoptimizedcount",
    "group": "Conversations",
    "name": "Search conversations with exact count",
    "method": "POST",
    "path": "/api/ext/v3/conversations/query/optimized",
    "description": "Search conversations with exact count via WATI (Conversations). Upstream path: /api/ext/v3/conversations/query/optimized",
    "docsSlug": "reference/queryconversationswithoptimizedcount"
  },
  {
    "id": "gettemplateperformance",
    "group": "Broadcasts",
    "name": "Template campaign performance",
    "method": "POST",
    "path": "/api/ext/v3/broadcasts/performance",
    "description": "Template campaign performance via WATI (Broadcasts). Upstream path: /api/ext/v3/broadcasts/performance",
    "docsSlug": "reference/gettemplateperformance"
  },
  {
    "id": "sendtemplatemessagecsv",
    "group": "Legacy",
    "name": "Send template CSV",
    "method": "POST",
    "path": "/api/v1/sendTemplateMessageCSV",
    "description": "Send template CSV via WATI (Legacy). Upstream path: /api/v1/sendTemplateMessageCSV",
    "docsSlug": "v2.5/reference/sendtemplatemessagecsv",
    "query": "template_name={template_name}&broadcast_name={broadcast_name}"
  },
  {
    "id": "sendinteractivebuttonsmessage",
    "group": "Legacy",
    "name": "Send buttons",
    "method": "POST",
    "path": "/api/v1/sendInteractiveButtonsMessage",
    "description": "Send buttons via WATI (Legacy). Upstream path: /api/v1/sendInteractiveButtonsMessage",
    "docsSlug": "v2.5/reference/sendinteractivebuttonsmessage"
  },
  {
    "id": "sendinteractivelistmessage",
    "group": "Legacy",
    "name": "Send interactive list",
    "method": "POST",
    "path": "/api/v1/sendInteractiveListMessage",
    "description": "Send interactive list via WATI (Legacy). Upstream path: /api/v1/sendInteractiveListMessage",
    "docsSlug": "v2.5/reference/sendinteractivelistmessage"
  },
  {
    "id": "v2_sendtemplatemessage",
    "group": "Legacy",
    "name": "Send template message (v2)",
    "method": "POST",
    "path": "/api/v2/sendTemplateMessage",
    "description": "Send template message (v2) via WATI (Legacy). Upstream path: /api/v2/sendTemplateMessage",
    "docsSlug": "v2.5/reference/v2_sendtemplatemessage",
    "query": "whatsappNumber={whatsappNumber}",
    "body": {
      "template_name": "<approved_template>",
      "broadcast_name": "<APPNAME>",
      "channel_number": "<channel_number>",
      "parameters": [
        {
          "name": "name",
          "value": "<value>"
        }
      ]
    }
  },
  {
    "id": "v2_sendtemplatemessages",
    "group": "Legacy",
    "name": "Send template batch (v2)",
    "method": "POST",
    "path": "/api/v2/sendTemplateMessages",
    "description": "Send template batch (v2) via WATI (Legacy). Upstream path: /api/v2/sendTemplateMessages",
    "docsSlug": "v2.5/reference/v2_sendtemplatemessages",
    "body": {
      "template_name": "<approved_template>",
      "broadcast_name": "<APPNAME>",
      "channel_number": "<channel_number>",
      "receivers": [
        {
          "whatsappNumber": "<country_code_and_number>",
          "customParams": [
            {
              "name": "name",
              "value": "<value>"
            }
          ]
        }
      ]
    }
  },
  {
    "id": "getcontacts",
    "group": "Legacy",
    "name": "List contacts (v1)",
    "method": "GET",
    "path": "/api/v1/getContacts",
    "description": "List contacts (v1) via WATI (Legacy). Upstream path: /api/v1/getContacts",
    "docsSlug": "v2.5/reference/getcontacts"
  },
  {
    "id": "updatecontactattributes",
    "group": "Legacy",
    "name": "Update contact attributes",
    "method": "POST",
    "path": "/api/v1/updateContactAttributes/{target}",
    "description": "Update contact attributes via WATI (Legacy). Upstream path: /api/v1/updateContactAttributes/{target}",
    "docsSlug": "v2.5/reference/updatecontactattributes"
  },
  {
    "id": "updatecontactattributesformulticontacts",
    "group": "Legacy",
    "name": "Update attributes in bulk",
    "method": "POST",
    "path": "/api/v1/updateContactAttributesForMultiContacts",
    "description": "Update attributes in bulk via WATI (Legacy). Upstream path: /api/v1/updateContactAttributesForMultiContacts",
    "docsSlug": "v2.5/reference/updatecontactattributesformulticontacts"
  },
  {
    "id": "addcontact",
    "group": "Legacy",
    "name": "Add contact (v1)",
    "method": "POST",
    "path": "/api/v1/addContact/{whatsappNumber}",
    "description": "Add contact (v1) via WATI (Legacy). Upstream path: /api/v1/addContact/{whatsappNumber}",
    "docsSlug": "v2.5/reference/addcontact"
  },
  {
    "id": "getchatbots",
    "group": "Legacy",
    "name": "List chatbots (v1)",
    "method": "GET",
    "path": "/api/v1/chatbots",
    "description": "List chatbots (v1) via WATI (Legacy). Upstream path: /api/v1/chatbots",
    "docsSlug": "v2.5/reference/getchatbots"
  },
  {
    "id": "startchatbot",
    "group": "Legacy",
    "name": "Start chatbot (v1)",
    "method": "POST",
    "path": "/api/v1/chatbots/start",
    "description": "Start chatbot (v1) via WATI (Legacy). Upstream path: /api/v1/chatbots/start",
    "docsSlug": "v2.5/reference/startchatbot",
    "query": "chatbotId={chatbotId}"
  },
  {
    "id": "getmedia",
    "group": "Legacy",
    "name": "Download media",
    "method": "GET",
    "path": "/api/v1/getMedia",
    "description": "Download media via WATI (Legacy). Upstream path: /api/v1/getMedia",
    "docsSlug": "v2.5/reference/getmedia",
    "query": "fileName={fileName}"
  },
  {
    "id": "assignoperator",
    "group": "Legacy",
    "name": "Assign operator (v1)",
    "method": "POST",
    "path": "/api/v1/assignOperator",
    "description": "Assign operator (v1) via WATI (Legacy). Upstream path: /api/v1/assignOperator",
    "docsSlug": "v2.5/reference/assignoperator"
  },
  {
    "id": "assignteam",
    "group": "Legacy",
    "name": "Assign team (v1)",
    "method": "POST",
    "path": "/api/v1/assignTeam",
    "description": "Assign team (v1) via WATI (Legacy). Upstream path: /api/v1/assignTeam",
    "docsSlug": "v2.5/reference/assignteam",
    "query": "teams={teams}"
  },
  {
    "id": "updatechatstatus",
    "group": "Legacy",
    "name": "Update chat status (v1)",
    "method": "POST",
    "path": "/api/v1/updateChatStatus",
    "description": "Update chat status (v1) via WATI (Legacy). Upstream path: /api/v1/updateChatStatus",
    "docsSlug": "v2.5/reference/updatechatstatus"
  }
];

export const SERVICE_DOCS: ServiceDocSpec[] = [
  {
    slug: "wati",
    name: "WATI",
    category: "Messaging · WhatsApp Business",
    tagline:
      "All 124 WATI v3, Legacy v1/v2, Templates, Conversations, Contacts, Broadcasts, Calls, Chatbots, and Webhook APIs through your APIMAN app route.",
    upstreamBaseUrl: "https://live-mt-server.wati.io/<tenant_id>",
    authMode: "app_password",
    gatewayBaseTemplate: "/wati/<APPNAME>/api/...",
    authSummary:
      "Authenticate every WATI request using your application slug (<APPNAME>) in the URL path and your application Bearer password (<APP-PASSWORD>) in the Authorization header. APIMAN strips your app credential and injects the encrypted upstream WATI token automatically.",
    headers: [
      {
        name: "Authorization",
        value: "Bearer <APP-PASSWORD>",
        required: true,
        note: "Your application Bearer password set in Applications (or an apm_* API key scoped to proxy:wati).",
      },
      {
        name: "Content-Type",
        value: "application/json",
        required: false,
        note: "Required for JSON POST/PUT/PATCH requests (omit for multipart/form-data file uploads).",
      },
      {
        name: "X-APIMAN-Connection-ID",
        value: "<provider_connection_uuid>",
        required: false,
        note: "Optional when an application has a single active WATI connection; required if multiple WATI connections are assigned.",
      },
    ],
    rateLimitNotes: [
      "WATI v3 endpoints (/api/ext/v3/...) automatically route to your WATI workspace origin, while legacy v1/v2 endpoints keep your configured tenant path segment.",
      "Per-operation minute limits can be configured per WATI endpoint in Services -> <App> -> APIs & limits.",
      "Upstream /rotateToken administration paths are blocked by the gateway for application safety (403 ROUTE_DENIED).",
    ],
    endpoints: WATI_ENDPOINTS,
  },
  {
    slug: "sarvam",
    name: "Sarvam AI",
    category: "AI · Indian Languages, Chat & Speech",
    tagline:
      "Chat completions, streaming SSE, model discovery, text-to-speech, speech-to-text, translation, language detection, and transliteration.",
    upstreamBaseUrl: "https://api.sarvam.ai",
    authMode: "app_password",
    gatewayBaseTemplate: "/sarvam/<APPNAME>/api/...",
    authSummary:
      "Send requests to /sarvam/<APPNAME>/api/<endpoint> with Authorization: Bearer <APP-PASSWORD>. APIMAN strips the /api prefix and forwards the request with your encrypted api-subscription-key header.",
    headers: [
      {
        name: "Authorization",
        value: "Bearer <APP-PASSWORD>",
        required: true,
        note: "Application Bearer password (or apm_* API key with proxy:sarvam scope).",
      },
      {
        name: "Content-Type",
        value: "application/json",
        required: false,
        note: "Required for JSON endpoints; use multipart/form-data for speech-to-text audio uploads.",
      },
      {
        name: "X-APIMAN-Connection-ID",
        value: "<provider_connection_uuid>",
        required: false,
        note: "Optional connection selector when multiple Sarvam AI connections are assigned.",
      },
    ],
    rateLimitNotes: [
      "Use /sarvam/<APPNAME>/api/v1/chat/completions for chat completions (non-streaming and stream: true SSE).",
      "Rate limits and monthly request quotas configured on the application's Sarvam AI service apply uniformly across all endpoints.",
    ],
    endpoints: [
      {
        id: "sarvam-chat",
        group: "Chat",
        name: "Chat Completions",
        method: "POST",
        path: "/v1/chat/completions",
        description: "Generate chat completions with Sarvam AI models (e.g. sarvam-m, sarvam-105b).",
        body: {
          model: "sarvam-m",
          messages: [
            { role: "system", content: "You are a helpful multilingual assistant." },
            { role: "user", content: "Explain diabetes care in simple Tamil and English." },
          ],
          temperature: 0.3,
          max_tokens: 512,
          stream: false,
        },
      },
      {
        id: "sarvam-chat-stream",
        group: "Streaming",
        name: "Chat Completions (SSE Stream)",
        method: "POST",
        path: "/v1/chat/completions",
        description: "Stream Server-Sent Events (SSE) token chunks in real time from Sarvam AI.",
        body: {
          model: "sarvam-m",
          messages: [{ role: "user", content: "Write a warm welcome message in Hindi." }],
          stream: true,
        },
        notes: ["Read the response as text/event-stream; chunks arrive prefixed with data: and terminate with data: [DONE]."],
      },
      {
        id: "sarvam-models",
        group: "Models",
        name: "List Models",
        method: "GET",
        path: "/v2/models",
        description: "Retrieve available Sarvam AI models for your subscription.",
      },
      {
        id: "sarvam-tts",
        group: "Speech",
        name: "Text to Speech",
        method: "POST",
        path: "/text-to-speech",
        description: "Convert Indian-language or English text into spoken audio (base64 WAV).",
        body: {
          inputs: ["Welcome to MAPIMS Hospital patient support."],
          target_language_code: "ta-IN",
          speaker: "anushka",
          model: "bulbul:v2",
          pace: 1.0,
        },
      },
      {
        id: "sarvam-stt",
        group: "Speech",
        name: "Speech to Text",
        method: "POST",
        path: "/speech-to-text",
        description: "Transcribe audio files in Indian languages to text using Saaras/Saarika.",
        multipartHint: 'file=@"/path/to/audio.wav" and model=saarika:v2.5 and language_code=ta-IN',
      },
      {
        id: "sarvam-stt-translate",
        group: "Speech",
        name: "Speech to Text Translate",
        method: "POST",
        path: "/speech-to-text-translate",
        description: "Transcribe speech in an Indian language directly into English text.",
        multipartHint: 'file=@"/path/to/audio.wav" and model=saaras:v2',
      },
      {
        id: "sarvam-translate",
        group: "Translation",
        name: "Translate Text",
        method: "POST",
        path: "/translate",
        description: "Translate text between English and supported Indian languages.",
        body: {
          input: "Your lab report is ready for collection.",
          source_language_code: "en-IN",
          target_language_code: "ta-IN",
          model: "mayura:v1",
          mode: "formal",
        },
      },
      {
        id: "sarvam-lid",
        group: "Language",
        name: "Identify Language",
        method: "POST",
        path: "/text-lid",
        description: "Detect language code and script from input text.",
        body: {
          input: "வணக்கம், உங்கள் அப்பாயிண்ட்மெண்ட் உறுதி செய்யப்பட்டது.",
        },
      },
      {
        id: "sarvam-transliterate",
        group: "Language",
        name: "Transliterate Text",
        method: "POST",
        path: "/transliterate",
        description: "Convert text phonetically across scripts (e.g. Latin to Devanagari/Tamil).",
        body: {
          input: "namaste",
          source_language_code: "en-IN",
          target_language_code: "hi-IN",
        },
      },
    ],
  },
  {
    slug: "openrouter",
    name: "OpenRouter",
    category: "AI · Multi-Provider Model Router",
    tagline:
      "Access OpenAI, Anthropic, Meta Llama, Google, Mistral, and DeepSeek models through one OpenAI-compatible APIMAN route.",
    upstreamBaseUrl: "https://openrouter.ai/api",
    authMode: "app_password",
    gatewayBaseTemplate: "/openrouter/<APPNAME>/api/...",
    authSummary:
      "Send OpenAI-compatible requests to /openrouter/<APPNAME>/api/v1/... with Authorization: Bearer <APP-PASSWORD>. APIMAN replaces the Bearer token with your vaulted OpenRouter API key.",
    headers: [
      {
        name: "Authorization",
        value: "Bearer <APP-PASSWORD>",
        required: true,
        note: "Application Bearer password (or apm_* API key with proxy:openrouter scope).",
      },
      {
        name: "Content-Type",
        value: "application/json",
        required: true,
        note: "Required for POST completion requests.",
      },
      {
        name: "X-APIMAN-Connection-ID",
        value: "<provider_connection_uuid>",
        required: false,
        note: "Optional when one OpenRouter connection is active.",
      },
    ],
    rateLimitNotes: [
      "Works drop-in with the official OpenAI JS/Python SDK by setting baseURL / base_url to <ORIGIN>/openrouter/<APPNAME>/api/v1 and apiKey to <APP-PASSWORD>.",
      "Model allow/deny policies configured in APIMAN are evaluated against the JSON body's model field.",
    ],
    endpoints: [
      {
        id: "openrouter-chat",
        group: "Chat",
        name: "Chat Completions",
        method: "POST",
        path: "/v1/chat/completions",
        description: "Send a chat completion request to any OpenRouter model slug.",
        body: {
          model: "openai/gpt-4o-mini",
          messages: [
            { role: "system", content: "Be concise and accurate." },
            { role: "user", content: "Summarize APIMAN gateway benefits in 3 bullet points." },
          ],
          temperature: 0.4,
          max_tokens: 512,
        },
      },
      {
        id: "openrouter-stream",
        group: "Streaming",
        name: "Chat Completions (SSE Stream)",
        method: "POST",
        path: "/v1/chat/completions",
        description: "Stream token deltas from OpenRouter via Server-Sent Events.",
        body: {
          model: "anthropic/claude-3.5-sonnet",
          messages: [{ role: "user", content: "Draft a short API onboarding checklist." }],
          stream: true,
        },
      },
      {
        id: "openrouter-tools",
        group: "Chat",
        name: "Tool / Function Calling",
        method: "POST",
        path: "/v1/chat/completions",
        description: "Invoke structured tool calls using OpenAI-compatible function schemas.",
        body: {
          model: "openai/gpt-4o-mini",
          messages: [{ role: "user", content: "Check appointment slots for tomorrow." }],
          tools: [
            {
              type: "function",
              function: {
                name: "get_slots",
                description: "Get available appointment slots for a date",
                parameters: {
                  type: "object",
                  properties: { date: { type: "string" } },
                  required: ["date"],
                },
              },
            },
          ],
        },
      },
      {
        id: "openrouter-models",
        group: "Models",
        name: "List Models & Pricing",
        method: "GET",
        path: "/v1/models",
        description: "List all models available on OpenRouter with context length and pricing metadata.",
      },
      {
        id: "openrouter-key",
        group: "Account",
        name: "Key & Credit Status",
        method: "GET",
        path: "/v1/auth/key",
        description: "Inspect credit limit, usage, and rate limits for the bound OpenRouter connection.",
      },
      {
        id: "openrouter-generation",
        group: "Account",
        name: "Generation Metadata",
        method: "GET",
        path: "/v1/generation",
        query: "id=<generation_id>",
        description: "Fetch exact token usage, upstream provider, and cost for a completed generation ID.",
      },
    ],
  },
  {
    slug: "gemini",
    name: "Google Gemini",
    category: "AI · Native Gemini & OpenAI-Compat",
    tagline:
      "Call Gemini REST (:generateContent, :streamGenerateContent, embeddings, token counting) or Gemini's OpenAI-compatible endpoint.",
    upstreamBaseUrl: "https://generativelanguage.googleapis.com",
    authMode: "app_password",
    gatewayBaseTemplate: "/gemini/<APPNAME>/api/...",
    authSummary:
      "Authenticate to /gemini/<APPNAME>/api/... with Authorization: Bearer <APP-PASSWORD>. APIMAN injects the upstream x-goog-api-key header automatically so your client never holds a Google AI Studio key.",
    headers: [
      {
        name: "Authorization",
        value: "Bearer <APP-PASSWORD>",
        required: true,
        note: "Application Bearer password (or apm_* API key with proxy:gemini scope).",
      },
      {
        name: "Content-Type",
        value: "application/json",
        required: true,
        note: "Required for POST generation, embedding, and token count requests.",
      },
    ],
    rateLimitNotes: [
      "Supports both Google's native /v1beta/models/{model}:generateContent format and the OpenAI-compatible /v1beta/openai/chat/completions endpoint.",
      "Never pass ?key=... in the query string — APIMAN injects x-goog-api-key server-side.",
    ],
    endpoints: [
      {
        id: "gemini-generate",
        group: "Generate",
        name: "Generate Content",
        method: "POST",
        path: "/v1beta/models/gemini-2.5-flash:generateContent",
        description: "Generate text or multimodal responses using the native Gemini REST API.",
        body: {
          systemInstruction: {
            parts: [{ text: "Be concise and helpful." }],
          },
          contents: [
            {
              role: "user",
              parts: [{ text: "Explain REST API rate limiting in 3 sentences." }],
            },
          ],
          generationConfig: {
            temperature: 0.4,
            maxOutputTokens: 512,
          },
        },
      },
      {
        id: "gemini-stream",
        group: "Streaming",
        name: "Stream Generate Content (SSE)",
        method: "POST",
        path: "/v1beta/models/gemini-2.5-flash:streamGenerateContent",
        query: "alt=sse",
        description: "Stream Gemini responses using Server-Sent Events (?alt=sse).",
        body: {
          contents: [
            {
              role: "user",
              parts: [{ text: "Write a step-by-step checklist for testing webhooks." }],
            },
          ],
        },
      },
      {
        id: "gemini-openai",
        group: "Chat",
        name: "OpenAI-Compatible Chat",
        method: "POST",
        path: "/v1beta/openai/chat/completions",
        description: "Call Gemini models using the standard OpenAI chat completions JSON format.",
        body: {
          model: "gemini-2.5-flash",
          messages: [
            { role: "system", content: "You are a concise assistant." },
            { role: "user", content: "List 5 HTTP status codes every gateway should document." },
          ],
        },
      },
      {
        id: "gemini-embed",
        group: "Embeddings",
        name: "Embed Content",
        method: "POST",
        path: "/v1beta/models/text-embedding-004:embedContent",
        description: "Generate vector embeddings for search, clustering, or RAG.",
        body: {
          content: {
            parts: [{ text: "APIMAN unified API gateway documentation" }],
          },
        },
      },
      {
        id: "gemini-count-tokens",
        group: "Utilities",
        name: "Count Tokens",
        method: "POST",
        path: "/v1beta/models/gemini-2.5-flash:countTokens",
        description: "Count prompt tokens before sending a large request.",
        body: {
          contents: [
            {
              role: "user",
              parts: [{ text: "How many tokens is this prompt?" }],
            },
          ],
        },
      },
      {
        id: "gemini-models",
        group: "Models",
        name: "List Gemini Models",
        method: "GET",
        path: "/v1beta/models",
        description: "List available Gemini models and supported generation methods.",
      },
    ],
  },
  {
    slug: "groq",
    name: "Groq",
    category: "AI · Ultra-Fast LPU Inference & Whisper",
    tagline:
      "Low-latency Llama, Mixtral, Gemma, and DeepSeek chat completions plus Whisper audio transcription and translation.",
    upstreamBaseUrl: "https://api.groq.com/openai",
    authMode: "app_password",
    gatewayBaseTemplate: "/groq/<APPNAME>/api/...",
    authSummary:
      "Send requests to /groq/<APPNAME>/api/v1/... with Authorization: Bearer <APP-PASSWORD>. Compatible with OpenAI SDKs by pointing baseURL/base_url to <ORIGIN>/groq/<APPNAME>/api/v1.",
    headers: [
      {
        name: "Authorization",
        value: "Bearer <APP-PASSWORD>",
        required: true,
        note: "Application Bearer password (or apm_* API key with proxy:groq scope).",
      },
      {
        name: "Content-Type",
        value: "application/json",
        required: false,
        note: "Required for JSON endpoints; omit for multipart audio uploads.",
      },
    ],
    rateLimitNotes: [
      "OpenAI-compatible SDKs work out of the box with baseURL = <ORIGIN>/groq/<APPNAME>/api/v1 and apiKey = <APP-PASSWORD>.",
      "Supports streaming SSE and structured JSON responses (response_format).",
    ],
    endpoints: [
      {
        id: "groq-chat",
        group: "Chat",
        name: "Chat Completions",
        method: "POST",
        path: "/v1/chat/completions",
        description: "Run ultra-fast chat completions on Groq LPU models (e.g. llama-3.3-70b-versatile).",
        body: {
          model: "llama-3.3-70b-versatile",
          messages: [
            { role: "system", content: "Respond clearly and concisely." },
            { role: "user", content: "What are the advantages of an API gateway?" },
          ],
          temperature: 0.3,
          max_tokens: 512,
        },
      },
      {
        id: "groq-stream",
        group: "Streaming",
        name: "Chat Completions (SSE Stream)",
        method: "POST",
        path: "/v1/chat/completions",
        description: "Stream low-latency token deltas via Server-Sent Events.",
        body: {
          model: "llama-3.1-8b-instant",
          messages: [{ role: "user", content: "Give a 4-line summary of HTTP/2." }],
          stream: true,
        },
      },
      {
        id: "groq-json",
        group: "Chat",
        name: "Structured JSON Output",
        method: "POST",
        path: "/v1/chat/completions",
        description: "Force valid JSON output using response_format: json_object.",
        body: {
          model: "llama-3.3-70b-versatile",
          response_format: { type: "json_object" },
          messages: [
            {
              role: "system",
              content: 'Extract fields and return JSON with keys "intent" and "priority".',
            },
            { role: "user", content: "Urgent: patient discharge summary needs review." },
          ],
        },
      },
      {
        id: "groq-transcribe",
        group: "Audio",
        name: "Audio Transcriptions (Whisper)",
        method: "POST",
        path: "/v1/audio/transcriptions",
        description: "Transcribe audio files quickly with Whisper Large v3 Turbo.",
        multipartHint: 'file=@"/path/to/audio.mp3" and model=whisper-large-v3-turbo',
      },
      {
        id: "groq-translate",
        group: "Audio",
        name: "Audio Translations (Whisper)",
        method: "POST",
        path: "/v1/audio/translations",
        description: "Translate spoken audio into English text.",
        multipartHint: 'file=@"/path/to/audio.mp3" and model=whisper-large-v3',
      },
      {
        id: "groq-models",
        group: "Models",
        name: "List Groq Models",
        method: "GET",
        path: "/v1/models",
        description: "List all active Groq inference and audio models.",
      },
    ],
  },
  {
    slug: "unified",
    name: "Unified AI Chat",
    category: "AI · Normalized Multi-Provider Endpoint",
    tagline:
      "Call OpenRouter, Sarvam AI, Google Gemini, Groq, OpenAI, or OpenAI-Compatible with one canonical request/response and SSE schema.",
    upstreamBaseUrl: "Gateway Built-in Adapter",
    authMode: "api_key",
    gatewayBaseTemplate: "/api/ai/v1/chat/completions",
    authSummary:
      "Note: Unlike /{provider}/<APPNAME>/api/... (which uses <APPNAME> + <APP-PASSWORD>), the unified /api/ai/v1/chat/completions route requires an organization-issued scoped API key (apm_...) with chat:completions, chat:all, or chat:<provider> scope.",
    headers: [
      {
        name: "Authorization",
        value: "Bearer <APIMAN_API_KEY>",
        required: true,
        note: "Requires an apm_* scoped API key (not <APP-PASSWORD>). For <APPNAME> + <APP-PASSWORD>, use /{provider}/<APPNAME>/api/...",
      },
      {
        name: "Content-Type",
        value: "application/json",
        required: true,
        note: "Must be application/json.",
      },
      {
        name: "X-APIMAN-Connection-ID",
        value: "<provider_connection_uuid>",
        required: false,
        note: "Required only when the application has multiple active connections for the target provider.",
      },
    ],
    rateLimitNotes: [
      "Switch providers (openrouter, sarvam, gemini, groq) simply by changing the provider and model JSON fields.",
      "Streaming returns normalized SSE frames: event: delta, event: done, and data: [DONE].",
    ],
    endpoints: [
      {
        id: "unified-nonstream",
        group: "Unified Chat",
        name: "Unified Chat Completion",
        method: "POST",
        path: "/api/ai/v1/chat/completions",
        description: "Send one canonical payload across OpenRouter, Sarvam AI, Gemini, or Groq.",
        body: {
          provider: "openrouter",
          model: "openai/gpt-4o-mini",
          messages: [
            { role: "system", content: "Be concise." },
            { role: "user", content: "Hello from APIMAN unified chat!" },
          ],
          temperature: 0.4,
          max_tokens: 256,
          stream: false,
        },
      },
      {
        id: "unified-stream",
        group: "Streaming",
        name: "Unified Chat Completion (Normalized SSE)",
        method: "POST",
        path: "/api/ai/v1/chat/completions",
        description: "Stream normalized event: delta and event: done SSE frames across any AI provider.",
        body: {
          provider: "gemini",
          model: "gemini-2.5-flash",
          messages: [{ role: "user", content: "Summarize WhatsApp template guidelines." }],
          stream: true,
        },
      },
    ],
  },
];

export function buildGatewayEndpointUrl(
  origin: string,
  service: ServiceDocSpec,
  endpoint: DocEndpoint,
  appName = DEFAULT_APP_NAME,
): string {
  const cleanOrigin = origin.replace(/\/+$/, "");
  const cleanApp = (appName || DEFAULT_APP_NAME).trim() || DEFAULT_APP_NAME;
  const querySuffix = endpoint.query ? `?${endpoint.query}` : "";
  if (service.authMode === "api_key") {
    return `${cleanOrigin}${endpoint.path}${querySuffix}`;
  }
  if (service.slug === "wati") {
    return `${cleanOrigin}/wati/${cleanApp}${endpoint.path}${querySuffix}`;
  }
  return `${cleanOrigin}/${service.slug}/${cleanApp}/api${endpoint.path}${querySuffix}`;
}

function shellQuote(value: string): string {
  return `'${value.replaceAll("'", "'\\''")}'`;
}

function toPythonLiteral(value: unknown, indent = 0): string {
  const pad = " ".repeat(indent);
  const nextPad = " ".repeat(indent + 4);
  if (value === null) return "None";
  if (typeof value === "boolean") return value ? "True" : "False";
  if (typeof value === "number" || typeof value === "string") return JSON.stringify(value);
  if (Array.isArray(value)) {
    if (value.length === 0) return "[]";
    return `[\n${value.map((item) => `${nextPad}${toPythonLiteral(item, indent + 4)}`).join(",\n")}\n${pad}]`;
  }
  const entries = Object.entries(value as Record<string, unknown>);
  if (entries.length === 0) return "{}";
  return `{\n${entries
    .map(([k, v]) => `${nextPad}${JSON.stringify(k)}: ${toPythonLiteral(v, indent + 4)}`)
    .join(",\n")}\n${pad}}`;
}

export function buildCodeExample(
  origin: string,
  service: ServiceDocSpec,
  endpoint: DocEndpoint,
  lang: DocLang,
  appName = DEFAULT_APP_NAME,
  appPassword = DEFAULT_APP_PASSWORD,
): string {
  const url = buildGatewayEndpointUrl(origin, service, endpoint, appName);
  const authValue =
    service.authMode === "api_key"
      ? "<APIMAN_API_KEY>"
      : (appPassword || DEFAULT_APP_PASSWORD).trim() || DEFAULT_APP_PASSWORD;

  if (lang === "curl") {
    const lines = [
      `curl --globoff -X ${endpoint.method} ${shellQuote(url)}`,
      `  -H "Authorization: Bearer ${authValue}"`,
    ];
    if (endpoint.multipartHint) {
      lines.push(`  # Multipart form upload: ${endpoint.multipartHint}`);
      lines.push(`  -F 'file=@/path/to/file'`);
    } else if (endpoint.body !== undefined) {
      lines.push(`  -H "Content-Type: application/json"`);
      lines.push(`  --data ${shellQuote(JSON.stringify(endpoint.body, null, 2))}`);
    }
    return lines.join(" \\\n");
  }

  if (lang === "javascript") {
    if (endpoint.multipartHint) {
      return [
        `const form = new FormData();`,
        `// Fields: ${endpoint.multipartHint}`,
        `form.append("file", fileInput.files[0]);`,
        ``,
        `const response = await fetch(${JSON.stringify(url)}, {`,
        `  method: ${JSON.stringify(endpoint.method)},`,
        `  headers: {`,
        `    Authorization: "Bearer ${authValue}",`,
        `  },`,
        `  body: form,`,
        `});`,
        `const data = await response.json();`,
        `console.log(data);`,
      ].join("\n");
    }

    const hasBody = endpoint.body !== undefined;
    const isStream =
      typeof endpoint.body === "object" &&
      endpoint.body !== null &&
      (endpoint.body as { stream?: unknown }).stream === true;
    const lines = [
      `const response = await fetch(${JSON.stringify(url)}, {`,
      `  method: ${JSON.stringify(endpoint.method)},`,
      `  headers: {`,
      `    Authorization: "Bearer ${authValue}",`,
      ...(hasBody ? [`    "Content-Type": "application/json",`] : []),
      `  },`,
      ...(hasBody ? [`  body: JSON.stringify(${JSON.stringify(endpoint.body, null, 2).replace(/\n/g, "\n  ")}),`] : []),
      `});`,
      ``,
      `if (!response.ok) {`,
      `  throw new Error(\`Gateway error \${response.status}: \${await response.text()}\`);`,
      `}`,
    ];
    if (isStream || endpoint.query === "alt=sse") {
      lines.push(
        `const reader = response.body.getReader();`,
        `const decoder = new TextDecoder();`,
        `while (true) {`,
        `  const { done, value } = await reader.read();`,
        `  if (done) break;`,
        `  console.log(decoder.decode(value, { stream: true }));`,
        `}`,
      );
    } else {
      lines.push(`const data = await response.json();`, `console.log(data);`);
    }
    return lines.join("\n");
  }

  // python
  if (endpoint.multipartHint) {
    return [
      `import requests`,
      ``,
      `url = ${JSON.stringify(url)}`,
      `headers = {"Authorization": "Bearer ${authValue}"}`,
      `# Fields: ${endpoint.multipartHint}`,
      `with open("/path/to/file", "rb") as f:`,
      `    response = requests.${endpoint.method.toLowerCase()}(`,
      `        url,`,
      `        headers=headers,`,
      `        files={"file": f},`,
      `        timeout=30,`,
      `    )`,
      `response.raise_for_status()`,
      `print(response.json())`,
    ].join("\n");
  }

  const pyLines = [
    `import requests`,
    ``,
    `url = ${JSON.stringify(url)}`,
    `headers = {`,
    `    "Authorization": "Bearer ${authValue}",`,
    ...(endpoint.body !== undefined ? [`    "Content-Type": "application/json",`] : []),
    `}`,
  ];
  const isStream =
    typeof endpoint.body === "object" &&
    endpoint.body !== null &&
    (endpoint.body as { stream?: unknown }).stream === true;
  if (endpoint.body !== undefined) {
    pyLines.push(`payload = ${toPythonLiteral(endpoint.body)}`);
  }
  if (isStream || endpoint.query === "alt=sse") {
    pyLines.push(
      `with requests.${endpoint.method.toLowerCase()}(`,
      `    url,`,
      `    headers=headers,`,
      ...(endpoint.body !== undefined ? [`    json=payload,`] : []),
      `    stream=True,`,
      `    timeout=60,`,
      `) as response:`,
      `    response.raise_for_status()`,
      `    for line in response.iter_lines(decode_unicode=True):`,
      `        if line:`,
      `            print(line)`,
    );
  } else {
    pyLines.push(
      `response = requests.${endpoint.method.toLowerCase()}(`,
      `    url,`,
      `    headers=headers,`,
      ...(endpoint.body !== undefined ? [`    json=payload,`] : []),
      `    timeout=30,`,
      `)`,
      `response.raise_for_status()`,
      `print(response.json())`,
    );
  }
  return pyLines.join("\n");
}
